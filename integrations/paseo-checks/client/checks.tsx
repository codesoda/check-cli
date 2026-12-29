import React from 'react';
import { Pressable, Text, TextInput, View } from 'react-native';
import { ScrollView } from '@getpaseo/plugin/client/ui';
import type { PluginTheme } from '@getpaseo/plugin';
import { choices, text, type CheckItem } from '../shared/checks.ts';
import { blocked, progress, waiting, type Submit, type ViewState } from './session.ts';

type Colors = PluginTheme['colors'];

function Button({ colors, label, disabled, onPress, active }: {
  colors: Colors; label: string; disabled: boolean; onPress: () => void; active?: boolean;
}) {
  return <Pressable accessibilityRole="button" accessibilityState={{ disabled, selected: active }}
    disabled={disabled} onPress={onPress} style={({ pressed }) => ({
      maxWidth: '100%', borderWidth: 1, borderColor: active ? colors.accent : colors.border,
      backgroundColor: pressed || active ? colors.surface2 : colors.surface1,
      paddingHorizontal: 10, paddingVertical: 7, borderRadius: 6,
    })}>
    <Text style={{ color: disabled ? colors.foregroundMuted : colors.foreground }}>{label}</Text>
  </Pressable>;
}

function Card({ item, archived, isBlocked, colors, submit, drafts }: {
  drafts: Map<string, string>;
  item: CheckItem; archived: boolean; isBlocked: boolean; colors: Colors; submit?: Submit;
}) {
  const [expanded, setExpanded] = React.useState(!archived && waiting(item));
  const [draft, setDraft] = React.useState(() => drafts.get(item.id) ?? '');
  React.useLayoutEffect(() => {
    if (draft) drafts.set(item.id, draft);
    else drafts.delete(item.id);
  }, [drafts, item.id, draft]);
  const color = colors.foreground;
  const done = item.status === 'done';
  const valid = draft.length > 0 && text.safeParse(draft).success;
  const options = choices(item);
  const meta = [item.id, item.type, item.assignee ? `@${item.assignee}` : 'unassigned',
    done ? 'done' : item.response !== null ? 'answered' : !archived && waiting(item) ? 'waiting for you' : 'open',
    isBlocked && 'blocked', item.comments.length > 0 && `comments: ${item.comments.length}`];
  function send(action: 'respond' | 'comment') {
    submit?.(item, action, draft, () => setDraft(current => current === draft ? '' : current));
  }
  return <View style={{ borderTopWidth: 1, borderColor: colors.border, gap: 6, paddingVertical: 6 }}>
    <Pressable accessibilityRole="button" accessibilityState={{ expanded }} onPress={() => setExpanded(!expanded)}
      style={{ paddingVertical: 4, gap: 3 }}>
      <Text style={{ color, fontWeight: '500' }}>{expanded ? '−' : '+'} {item.title}</Text>
      <Text style={{ color: colors.foregroundMuted, fontSize: 12 }}>{meta.filter(Boolean).join(' · ')}</Text>
    </Pressable>
    {expanded && <>
      {item.detail !== null && <Text selectable style={{ color }}>{item.detail}</Text>}
      {item.parent && <Text style={{ color }}>Parent: {item.parent}</Text>}
      {item.depends_on.length > 0 && <Text style={{ color }}>Depends on: {item.depends_on.join(', ')}</Text>}
      {item.comments.map((note, index) => <Text selectable key={index} style={{ color }}>{note.actor}: {note.text}</Text>)}
      {item.response !== null && <Text selectable style={{ color }}>Response: {item.response}</Text>}
      {item.resolution !== null && <Text selectable style={{ color }}>Resolution: {item.resolution}</Text>}
      {done || archived ? (!!draft && <Text selectable style={{ color }}>Unsent draft: {draft}</Text>) : <>
        {options.length > 0 && <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 4 }}>
          {options.map(([label, value], index) => <Button key={index} label={label} colors={colors}
            active={item.response === value} disabled={!submit}
            onPress={() => submit?.(item, 'choice', value)} />)}
        </View>}
        <TextInput accessibilityLabel={`Answer or comment for ${item.id}`} placeholder="Answer or comment"
          placeholderTextColor={colors.foregroundMuted} value={draft} onChangeText={setDraft} multiline
          style={{ color, minHeight: 52, borderColor: colors.border, borderWidth: 1, borderRadius: 6, padding: 7 }} />
        {!!draft && !valid && <Text style={{ color }}>Enter 1–20,000 characters, not just spaces, without control characters.</Text>}
        <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 4 }}>
          <Button colors={colors} label="Respond" disabled={!valid || !submit} onPress={() => send('respond')} />
          <Button colors={colors} label="Comment" disabled={!valid || !submit} onPress={() => send('comment')} />
        </View>
      </>}
    </>}
  </View>;
}

export function Checks({ state, colors, drafts }: {
  state: ViewState; colors: Colors; drafts: Map<string, string>;
}) {
  const { lists, submit, notice, error } = state;
  const items = new Map(lists?.flatMap(list => list.items.map(item => [item.id, item] as const)));
  const color = colors.foreground;
  return <View style={{ flex: 1 }}>
    {error && <Text accessibilityRole="alert" style={{ color, padding: 8 }}>{error}{lists && ' Showing stale data.'} Retrying.</Text>}
    {notice && <Text accessibilityLiveRegion="polite" style={{ color, padding: 8 }}>{notice}</Text>}
    {!submit && !error && !notice && <Text style={{ color, padding: 8 }}>{lists ? 'Refreshing stale data…' : 'Loading checks…'}</Text>}
    <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: 10, gap: 14 }}>
      {lists?.length === 0 && <Text style={{ color }}>No checklists yet.</Text>}
      {lists?.slice().sort((a, b) => Number(a.archived) - Number(b.archived) || a.title.localeCompare(b.title)).map(list => {
        const counts = progress(list);
        return <View key={list.prefix} style={{ gap: 5 }}>
          <Text accessibilityRole="header" style={{ color, fontWeight: '600' }}>{list.title}</Text>
          <Text style={{ color: colors.foregroundMuted }}>{list.prefix} · {counts.done}/{counts.total} resolved · {counts.waiting} waiting for you{list.archived && ' · archived (read-only)'}</Text>
          {counts.total === 0 && <Text style={{ color }}>No items yet.</Text>}
          {list.items.map(item => <Card key={item.id} item={item} archived={list.archived} drafts={drafts}
            isBlocked={blocked(item, items)} colors={colors} submit={submit} />)}
        </View>;
      })}
    </ScrollView>
  </View>;
}
