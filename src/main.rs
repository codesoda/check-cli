use anyhow::{anyhow, bail, Context, Result};
use axum::{extract::{Path, State}, http::{HeaderMap, StatusCode}, response::{Html, IntoResponse}, routing::{get, post}, Json, Router};
use clap::{Parser, Subcommand, Args};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, fs::{self, OpenOptions}, io::{self, Write}, path::{PathBuf, Path as FsPath}, time::Duration};

#[derive(Parser)]
#[command(version, about="Shared working memory for humans and agents")]
struct Cli {
    #[arg(long, global=true, env="CHECK_FILE", default_value=".check.json")] file: PathBuf,
    #[arg(long, global=true)] actor: Option<String>,
    #[arg(long, global=true)] json: bool,
    #[command(subcommand)] command: Command,
}
#[derive(Args, Clone, Default)]
struct Filter {
    #[arg(long="type")] kind: Option<String>,
    #[arg(long="assign")] assignee: Option<String>,
    #[arg(long, conflicts_with_all=["done","all"])] open: bool,
    #[arg(long, conflicts_with="all")] done: bool,
    #[arg(long)] all: bool,
    #[arg(long, conflicts_with="blocked")] ready: bool,
    #[arg(long)] blocked: bool,
    #[arg(long)] tree: bool,
}
#[derive(Subcommand)]
enum Command {
    Init { title: String }, Lists,
    List { prefix: Option<String>, #[command(flatten)] filter: Filter },
    Add { prefix: String, title: String, #[arg(long="type", default_value="item")] kind: String, #[arg(long="assign")] assignee: Option<String>, #[arg(long)] parent: Option<String>, #[arg(long,value_delimiter=',')] depends_on: Vec<String>, #[arg(long,value_delimiter=',')] options: Vec<String>, #[arg(long)] detail: Option<String> },
    Show { id: String }, Edit { id: String, title: String },
    Done { id: String, resolution: Option<String> }, Reopen { id: String },
    Comment { id: String, text: String }, Respond { id: String, response: String },
    Assign { id: String, assignee: String }, Type { id: String, kind: String },
    Parent { id: String, parent: Option<String>, #[arg(long)] clear: bool },
    Depend { id: String, dependencies: Vec<String>, #[arg(long)] clear: bool },
    Remove { id: String }, Clear { prefix: String }, Rename { prefix: String, title: String }, Archive { prefix: String },
    Types { prefix: Option<String> },
    History { target: Option<String>, #[arg(long,default_value_t=0)] since: u64 },
    Watch { prefix: Option<String>, #[arg(long="actor-filter")] actor_filter: Option<String>, #[arg(long)] since: Option<u64> },
    Open { prefix: Option<String>, #[arg(long,default_value_t=7345)] port: u16 },
    Serve { #[arg(long,default_value_t=7345)] port: u16 },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Event { seq: u64, at: String, actor: String, action: String, prefix: String, id: Option<String>, data: Value }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Note { actor: String, at: String, text: String }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Item {
    id: String, title: String, #[serde(rename="type")] kind: String, assignee: Option<String>, status: String,
    detail: Option<String>, parent: Option<String>, depends_on: Vec<String>, options: Vec<String>,
    comments: Vec<Note>, response: Option<String>, resolution: Option<String>, created_at: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct List { title: String, next_id: u64, archived: bool, items: BTreeMap<String, Item> }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Store { version: u32, seq: u64, lists: BTreeMap<String,List>, history: Vec<Event> }
impl Default for Store { fn default()->Self { Self{version:1,seq:0,lists:BTreeMap::new(),history:vec![]} } }
fn now()->String { chrono::Utc::now().to_rfc3339() }
fn normalized(s:&str)->String { s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() }
fn nonempty(s:&str)->Result<()> { if s.trim().is_empty(){bail!("value must not be empty")} Ok(()) }
fn prefix(id:&str)->Result<&str>{ id.rsplit_once('-').map(|(p,_)|p).ok_or_else(||anyhow!("invalid item ID: {id}")) }
impl Store {
    fn list(&self,p:&str)->Result<&List>{self.lists.get(p).ok_or_else(||anyhow!("unknown list: {p}"))}
    fn item(&self,id:&str)->Result<&Item>{self.list(prefix(id)?)?.items.get(id).ok_or_else(||anyhow!("unknown item: {id}"))}
    fn item_mut(&mut self,id:&str)->Result<&mut Item>{self.lists.get_mut(prefix(id)?).and_then(|l|l.items.get_mut(id)).ok_or_else(||anyhow!("unknown item: {id}"))}
    fn event(&mut self,actor:&str,action:&str,p:&str,id:Option<&str>,data:Value){self.seq+=1;self.history.push(Event{seq:self.seq,at:now(),actor:actor.into(),action:action.into(),prefix:p.into(),id:id.map(str::to_owned),data});}
    fn init(&mut self,title:String,actor:&str)->Result<String>{nonempty(&title)?; let norm=normalized(&title); if let Some((p,_))=self.lists.iter().find(|(_,l)|normalized(&l.title)==norm){return Ok(p.clone())} let hash=blake3::hash(norm.as_bytes()).to_hex().to_string(); let p=(6..=hash.len()).map(|n|hash[..n].to_owned()).find(|p|!self.lists.contains_key(p)).ok_or_else(||anyhow!("hash collision"))?; self.lists.insert(p.clone(),List{title:title.clone(),next_id:1,archived:false,items:BTreeMap::new()});self.event(actor,"list.created",&p,None,json!({"title":title}));Ok(p)}
    fn validate_edges(&self,id:&str,edges:&[String],parent:bool)->Result<()> { let mut stack=edges.to_vec(); let mut seen=BTreeSet::new(); while let Some(x)=stack.pop(){if x==id{bail!("relationship cycle")}; if !seen.insert(x.clone()){continue} let item=self.item(&x)?; if item.status=="removed"{bail!("removed relationship target: {x}")} if parent {if let Some(p)=&item.parent{stack.push(p.clone())}}else{stack.extend(item.depends_on.clone())}} Ok(()) }
    fn blocked(&self,i:&Item)->bool {i.depends_on.iter().any(|d|self.item(d).map(|x|x.status!="done").unwrap_or(true))}
    fn add(&mut self,p:&str,mut i:Item,actor:&str)->Result<Item>{nonempty(&i.title)?;nonempty(&i.kind)?;let l=self.list(p)?;if l.archived{bail!("list archived")} i.id=format!("{p}-{:04}",l.next_id);if let Some(parent)=&i.parent{self.validate_edges(&i.id,&[parent.clone()],true)?} self.validate_edges(&i.id,&i.depends_on,false)?;let l=self.lists.get_mut(p).unwrap();l.next_id+=1;l.items.insert(i.id.clone(),i.clone());self.event(actor,"item.added",p,Some(&i.id),json!(i));Ok(i)}
    fn mutate(&mut self,id:&str,actor:&str,action:&str,data:Value)->Result<Item>{let old=self.item(id)?;if old.status=="removed"{bail!("item removed")}; let text=|key:&str|->Result<String>{let s=data.get(key).and_then(Value::as_str).ok_or_else(||anyhow!("missing {key}"))?;nonempty(s)?;Ok(s.into())};
        if action=="parent"{if let Some(p)=data.get("parent").and_then(Value::as_str){self.validate_edges(id,&[p.into()],true)?}}
        let deps:Vec<String>=if action=="depend"{serde_json::from_value(data.get("depends_on").cloned().unwrap_or(json!([])))?}else{vec![]}; if action=="depend"{self.validate_edges(id,&deps,false)?}
        let i=self.item_mut(id)?; let event=match action {
            "edit"=>{i.title=text("title")?;"item.edited"}, "type"=>{i.kind=text("type")?;"item.typed"},
            "assign"=>{i.assignee=Some(text("assignee")?);"item.assigned"},
            "comment"=>{i.comments.push(Note{actor:actor.into(),at:now(),text:text("comment")?});"item.commented"},
            "respond"=>{i.response=Some(text("response")?);"item.responded"},
            "done"=>{i.status="done".into();i.resolution=data.get("resolution").and_then(Value::as_str).map(str::to_owned);"item.completed"},
            "reopen"=>{i.status="open".into();i.resolution=None;i.response=None;"item.reopened"},
            "remove"=>{i.status="removed".into();"item.removed"},
            "parent"=>{i.parent=data.get("parent").and_then(Value::as_str).map(str::to_owned);"item.parented"},
            "depend"=>{i.depends_on=deps;"item.dependencies_changed"}, _=>bail!("unknown action")};let result=i.clone();self.event(actor,event,prefix(id)?,Some(id),data);Ok(result)
    }
    fn list_action(&mut self,p:&str,actor:&str,action:&str,title:Option<String>)->Result<()> {self.list(p)?;if action=="rename"{let t=title.as_deref().ok_or_else(||anyhow!("missing title"))?;nonempty(t)?;if self.lists.iter().any(|(k,l)|k!=p&&normalized(&l.title)==normalized(t)){bail!("title already exists")}} let l=self.lists.get_mut(p).unwrap();match action{"rename"=>l.title=title.clone().unwrap(),"archive"=>l.archived=true,"clear"=>{for i in l.items.values_mut(){i.status="removed".into()}},_=>bail!("unknown action")};self.event(actor,&format!("list.{action}"),p,None,json!({"title":title}));Ok(())}
}
fn read(path:&FsPath)->Result<Store>{match fs::read(path){Ok(bytes)=>{let s:Store=serde_json::from_slice(&bytes).context("invalid check file")?;if s.version!=1{bail!("unsupported schema version")}Ok(s)},Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Store::default()),Err(e)=>Err(e.into())}}
fn transaction<T>(path:&FsPath,f:impl FnOnce(&mut Store)->Result<T>)->Result<T>{let dir=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(FsPath::new("."));let lock=OpenOptions::new().create(true).read(true).write(true).truncate(false).open(path.with_extension("lock"))?;lock.lock_exclusive()?;let mut s=read(path)?;let result=f(&mut s)?;let mut tmp=tempfile::NamedTempFile::new_in(dir)?;serde_json::to_writer_pretty(&mut tmp,&s)?;tmp.write_all(b"\n")?;tmp.as_file().sync_all()?;tmp.persist(path).map_err(|e|e.error)?;Ok(result)}
async fn tx<T:Send+'static>(path:PathBuf,f:impl FnOnce(&mut Store)->Result<T>+Send+'static)->Result<T>{tokio::task::spawn_blocking(move||transaction(&path,f)).await?}
fn print_value(v:&impl Serialize)->Result<()>{println!("{}",serde_json::to_string(v)?);Ok(())}
fn print_item(i:&Item,j:bool)->Result<()>{if j{print_value(i)}else{println!("[{}] {}",i.id,i.title);Ok(())}}
fn matching(s:&Store,p:Option<&str>,f:&Filter)->Result<Vec<Item>>{if let Some(p)=p{s.list(p)?;}Ok(s.lists.iter().filter(|(k,l)|p.map_or(!l.archived,|p|p==k.as_str())).flat_map(|(_,l)|l.items.values()).filter(|i|i.status!="removed"&&(f.all||if f.done{i.status=="done"}else{i.status=="open"})&&f.kind.as_ref().map_or(true,|k|k==&i.kind)&&f.assignee.as_ref().map_or(true,|a|Some(a)==i.assignee.as_ref())&&(!f.ready||(i.status=="open"&&!s.blocked(i)))&&(!f.blocked||(i.status=="open"&&s.blocked(i)))).cloned().collect())}
fn print_tree(items:&[Item],s:&Store){fn walk(i:&Item,items:&[Item],s:&Store,depth:usize,seen:&mut BTreeSet<String>){if !seen.insert(i.id.clone()){return}println!("{}[{}] {} {} {}{}","  ".repeat(depth),if i.status=="done"{"x"}else{" "},i.id,i.kind,i.title,if s.blocked(i){" (blocked)"}else{""});for child in items.iter().filter(|x|x.parent.as_deref()==Some(i.id.as_str())){walk(child,items,s,depth+1,seen)}}let mut seen=BTreeSet::new();for i in items.iter().filter(|i|i.parent.as_ref().map_or(true,|p|!items.iter().any(|x|&x.id==p))){walk(i,items,s,0,&mut seen)}for i in items{walk(i,items,s,0,&mut seen)}}
fn events(s:&Store,target:Option<&str>,since:u64,actor:Option<&str>)->Vec<Event>{s.history.iter().filter(|e|e.seq>since&&target.map_or(true,|t|e.prefix==t||e.id.as_deref()==Some(t))&&actor.map_or(true,|a|e.actor==a)).cloned().collect()}
async fn watch(path:PathBuf,p:Option<String>,actor:Option<String>,since:Option<u64>)->Result<()> {let s=read(&path)?;if let Some(p)=&p{s.list(p)?;}let mut cursor=since.unwrap_or(s.seq);loop{let s=read(&path)?;if s.seq<cursor{bail!("store sequence moved backwards")};for e in events(&s,p.as_deref(),cursor,actor.as_deref()){let mut out=io::stdout().lock();if let Err(e)=writeln!(out,"{}",serde_json::to_string(&e)?).and_then(|_|out.flush()){if e.kind()==io::ErrorKind::BrokenPipe{return Ok(())}return Err(e.into())}}cursor=s.seq;tokio::select!{_ = tokio::signal::ctrl_c()=>return Ok(()),_ = tokio::time::sleep(Duration::from_millis(250))=>{}}}}
#[derive(Clone)]struct Web { path:PathBuf, origin:String }
async fn snapshot(State(w):State<Web>,headers:HeaderMap)->impl IntoResponse{if headers.get("host").and_then(|x|x.to_str().ok())!=w.origin.strip_prefix("http://"){return (StatusCode::FORBIDDEN,Json(json!({"error":"invalid host"})))}match read(&w.path){Ok(s)=>(StatusCode::OK,Json(json!(s))),Err(e)=>(StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"error":e.to_string()})))}}
#[derive(Deserialize)]struct WebAction{ id:String, action:String, #[serde(default)] data:Value }
async fn web_action(State(w):State<Web>,headers:HeaderMap,Json(a):Json<WebAction>)->impl IntoResponse{if headers.get("origin").and_then(|x|x.to_str().ok())!=Some(w.origin.as_str()){return (StatusCode::FORBIDDEN,Json(json!({"error":"invalid origin"})))}match tx(w.path,move|s|s.mutate(&a.id,"user",&a.action,a.data)).await{Ok(i)=>(StatusCode::OK,Json(json!(i))),Err(e)=>(StatusCode::BAD_REQUEST,Json(json!({"error":e.to_string()})))}}
async fn page()->Html<&'static str>{Html(include_str!("index.html"))}
async fn list_page(Path(_):Path<String>)->Html<&'static str>{page().await}
async fn serve(path:PathBuf,port:u16,launch:Option<Option<String>>)->Result<()> {let listener=match tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,port)).await{Ok(l)=>l,Err(_) if launch.is_some()=>tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,0)).await?,Err(e)=>return Err(e.into())};let origin=format!("http://127.0.0.1:{}",listener.local_addr()?.port());let app=Router::new().route("/",get(page)).route("/{prefix}",get(list_page)).route("/api/state",get(snapshot)).route("/api/action",post(web_action)).with_state(Web{path,origin:origin.clone()});if let Some(p)=launch{let url=format!("{origin}/{}",p.unwrap_or_default());eprintln!("{url}");open::that(&url)?;}else{eprintln!("{origin}")}axum::serve(listener,app).with_graceful_shutdown(async{let _=tokio::signal::ctrl_c().await;}).await?;Ok(())}
#[tokio::main]
async fn main()->Result<()> {let Cli{file,actor,json:j,command}=Cli::parse();let path=std::path::absolute(file)?;let watch_actor=actor.clone();let actor=actor.unwrap_or_else(||"agent".into());match command{
Command::Init{title}=>{let p=tx(path,move|s|s.init(title,&actor)).await?;if j{print_value(&json!({"prefix":p}))?}else{println!("{p}")}},
Command::Add{prefix, title,kind,assignee,parent,depends_on,options,detail}=>{let i=Item{id:String::new(),title,kind,assignee,status:"open".into(),detail,parent,depends_on,options,comments:vec![],response:None,resolution:None,created_at:now()};let i=tx(path,move|s|s.add(&prefix,i,&actor)).await?;print_item(&i,j)?},
Command::Lists=>{let s=read(&path)?;if j{print_value(&s.lists)?}else{for(p,l)in s.lists{println!("{p} {}/{} {}{}",l.items.values().filter(|i|i.status=="done").count(),l.items.values().filter(|i|i.status!="removed").count(),l.title,if l.archived{" (archived)"}else{""})}}},
Command::List{prefix,filter}=>{let s=read(&path)?;let items=matching(&s,prefix.as_deref(),&filter)?;if j{print_value(&items)?}else if filter.tree{print_tree(&items,&s)}else{for i in items{println!("[{}] {} {} {}{}",if i.status=="done"{"x"}else{" "},i.id,i.kind,i.title,if s.blocked(&i){" (blocked)"}else{""})}}},
Command::Show{id}=>{let s=read(&path)?;let i=s.item(&id)?;println!("{}",serde_json::to_string_pretty(i)?)},
Command::Types{prefix}=>{let s=read(&path)?;let mut counts=BTreeMap::<String,[usize;2]>::new();for i in matching(&s,prefix.as_deref(),&Filter{all:true,..Default::default()})?{counts.entry(i.kind).or_default()[usize::from(i.status=="done")]+=1;}if j{print_value(&counts)?}else{for(k,v)in counts{println!("{k} {} open {} done",v[0],v[1])}}},
Command::History{target,since}=>{for e in events(&read(&path)?,target.as_deref(),since,None){print_value(&e)?}},
Command::Watch{prefix,actor_filter,since}=>watch(path,prefix,actor_filter.or(watch_actor),since).await?,
Command::Open{prefix,port}=>{if let Some(p)=&prefix{read(&path)?.list(p)?;}serve(path,port,Some(prefix)).await?},Command::Serve{port}=>serve(path,port,None).await?,
Command::Clear{prefix}=>tx(path,move|s|s.list_action(&prefix,&actor,"clear",None)).await?,Command::Archive{prefix}=>tx(path,move|s|s.list_action(&prefix,&actor,"archive",None)).await?,Command::Rename{prefix,title}=>tx(path,move|s|s.list_action(&prefix,&actor,"rename",Some(title))).await?,
other=>{let(id,action,data)=match other{Command::Edit{id,title}=>(id,"edit",json!({"title":title})),Command::Done{id,resolution}=>(id,"done",json!({"resolution":resolution})),Command::Reopen{id}=>(id,"reopen",json!({})),Command::Comment{id,text}=>(id,"comment",json!({"comment":text})),Command::Respond{id,response}=>(id,"respond",json!({"response":response})),Command::Assign{id,assignee}=>(id,"assign",json!({"assignee":assignee})),Command::Type{id,kind}=>(id,"type",json!({"type":kind})),Command::Parent{id,parent,clear}=>{if !clear&&parent.is_none(){bail!("provide parent or --clear")}(id,"parent",json!({"parent":if clear{None}else{parent}}))},Command::Depend{id,dependencies,clear}=>(id,"depend",json!({"depends_on":if clear{vec![]}else{dependencies}})),Command::Remove{id}=>(id,"remove",json!({})),_=>unreachable!()};let i=tx(path,move|s|s.mutate(&id,&actor,action,data)).await?;print_item(&i,j)?}
}Ok(())}

#[cfg(test)]
mod tests {
 use super::*;
 fn item(title:&str)->Item{Item{id:String::new(),title:title.into(),kind:"followup".into(),assignee:None,status:"open".into(),detail:None,parent:None,depends_on:vec![],options:vec![],comments:vec![],response:None,resolution:None,created_at:now()}}
 fn setup()->(Store,String){let mut s=Store::default();let p=s.init("Test list".into(),"agent").unwrap();(s,p)}
 #[test]fn deterministic_init(){let(mut s,p)=setup();assert_eq!(p,s.init(" TEST   LIST ".into(),"user").unwrap());assert_eq!(s.seq,1);assert_eq!(p,setup().1);}
 #[test]fn stable_ids_clear(){let(mut s,p)=setup();let a=s.add(&p,item("a"),"agent").unwrap();s.list_action(&p,"user","clear",None).unwrap();let b=s.add(&p,item("b"),"agent").unwrap();assert!(a.id.ends_with("0001"));assert!(b.id.ends_with("0002"));assert_eq!(s.item(&a.id).unwrap().status,"removed");}
 #[test]fn rename_keeps_id(){let(mut s,p)=setup();s.list_action(&p,"user","rename",Some("New".into())).unwrap();assert_eq!(s.init("new".into(),"agent").unwrap(),p);}
 #[test]fn responses_separate_from_completion(){let(mut s,p)=setup();let a=s.add(&p,item("a"),"agent").unwrap();s.mutate(&a.id,"user","respond",json!({"response":"yes"})).unwrap();assert_eq!(s.item(&a.id).unwrap().status,"open");s.mutate(&a.id,"agent","done",json!({"resolution":"yes"})).unwrap();assert_eq!(s.item(&a.id).unwrap().status,"done");s.mutate(&a.id,"user","reopen",json!({})).unwrap();assert!(s.item(&a.id).unwrap().response.is_none());}
 #[test]fn dependency_cycles_and_ready(){let(mut s,p)=setup();let a=s.add(&p,item("a"),"agent").unwrap();let mut b=item("b");b.depends_on.push(a.id.clone());let b=s.add(&p,b,"agent").unwrap();assert!(s.blocked(&b));assert!(s.mutate(&a.id,"agent","depend",json!({"depends_on":[b.id]})).is_err());s.mutate(&a.id,"agent","done",json!({})).unwrap();assert!(!s.blocked(&b));s.mutate(&a.id,"agent","remove",json!({})).unwrap();assert!(s.blocked(&b));}
 #[test]fn parent_cycles(){let(mut s,p)=setup();let a=s.add(&p,item("a"),"agent").unwrap();let mut b=item("b");b.parent=Some(a.id.clone());let b=s.add(&p,b,"agent").unwrap();assert!(s.mutate(&a.id,"agent","parent",json!({"parent":b.id})).is_err());assert!(!s.blocked(&b));}
 #[test]fn custom_type_filter(){let(mut s,p)=setup();let mut a=item("a");a.kind="banana".into();s.add(&p,a,"agent").unwrap();assert_eq!(matching(&s,Some(&p),&Filter{kind:Some("banana".into()),..Default::default()}).unwrap().len(),1);}
 #[test]fn history_filters(){let(mut s,p)=setup();let a=s.add(&p,item("a"),"agent").unwrap();s.mutate(&a.id,"user","comment",json!({"comment":"hi"})).unwrap();assert_eq!(events(&s,Some(&p),1,Some("user"))[0].seq,3);assert_eq!(events(&s,Some(&a.id),0,None).len(),2);}
 #[test]fn atomic_failure(){let d=tempfile::tempdir().unwrap();let path=d.path().join(".check.json");transaction(&path,|s|s.init("a".into(),"agent")).unwrap();let before=fs::read(&path).unwrap();let result:Result<()>=transaction(&path,|s|{s.init("b".into(),"agent")?;bail!("failure")});assert!(result.is_err());assert_eq!(before,fs::read(&path).unwrap());}
 #[test]fn concurrent_writers(){let d=tempfile::tempdir().unwrap();let path=d.path().join(".check.json");let p=transaction(&path,|s|s.init("a".into(),"agent")).unwrap();let threads:Vec<_>=(0..16).map(|n|{let path=path.clone();let p=p.clone();std::thread::spawn(move||transaction(&path,|s|s.add(&p,item(&n.to_string()),"agent")).unwrap())}).collect();for t in threads{t.join().unwrap();}let s=read(&path).unwrap();assert_eq!(s.list(&p).unwrap().items.len(),16);assert_eq!(s.seq,17);}
 #[test]fn corrupt_file_not_overwritten(){let d=tempfile::tempdir().unwrap();let p=d.path().join(".check.json");fs::write(&p,"bad").unwrap();assert!(transaction(&p,|s|s.init("a".into(),"agent")).is_err());assert_eq!(fs::read_to_string(p).unwrap(),"bad");}
 #[test]fn archived_rejects_add(){let(mut s,p)=setup();s.list_action(&p,"user","archive",None).unwrap();assert!(s.add(&p,item("a"),"agent").is_err());}
}
