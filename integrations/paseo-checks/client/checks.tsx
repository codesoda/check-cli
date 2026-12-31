import React from 'react';
import { Pressable, StyleSheet, Text, TextInput, View } from 'react-native';
import { Icon, ScrollView } from '@getpaseo/plugin/client/ui';
import type { PluginTheme } from '@getpaseo/plugin';
import { choices, MAX_TEXT_CODE_POINTS, text, type CheckItem, type CheckList } from '../shared/checks.ts';
import { blocked, hasDraftText, partitionItems, progress, waiting, type Submit, type ViewState } from './session.ts';

function Pill({ theme, label, icon, marker }: {
  theme: PluginTheme; label: string; icon?: string; marker?: string;
}) {
  const { colors } = theme;
  return <View style={[styles.pill, { backgroundColor: colors.surface2, borderColor: colors.border }]}>
    {icon && <Icon name={icon} size={12} color={marker ?? colors.foregroundMuted} />}
    {!icon && marker && <View style={[styles.dot, { backgroundColor: marker }]} />}
    <Text style={{ flexShrink: 1, color: colors.foreground, fontSize: theme.fontSize?.sm ?? 12 }}>{label}</Text>
  </View>;
}

function Button({ theme, label, disabled, onPress, selected }: {
  theme: PluginTheme; label: string; disabled: boolean; onPress: () => void; selected?: boolean;
}) {
  const { colors } = theme;
  return <Pressable accessibilityRole="button" accessibilityState={{ disabled, selected }}
    disabled={disabled} onPress={onPress} style={({ pressed }) => [styles.button, {
      borderColor: selected ? colors.accent : colors.border,
      backgroundColor: pressed || selected ? colors.surface2 : colors.surface1,
    }]}>
    <Text style={{ color: disabled ? colors.foregroundMuted : colors.foreground, fontSize: theme.fontSize?.base ?? 14 }}>{label}</Text>
  </Pressable>;
}

function Card({ item, archived, isBlocked, theme, submit, drafts, divided, onDiscard }: {
  drafts: Map<string, string>; onDiscard: () => void;
  item: CheckItem; archived: boolean; isBlocked: boolean; theme: PluginTheme; submit?: Submit; divided: boolean;
}) {
  const [expanded, setExpanded] = React.useState(() => hasDraftText(drafts.get(item.id)) || (!archived && waiting(item)));
  const [draft, setDraft] = React.useState(() => drafts.get(item.id) ?? '');
  React.useLayoutEffect(() => {
    if (draft) drafts.set(item.id, draft);
    else drafts.delete(item.id);
  }, [drafts, item.id, draft]);
  const { colors } = theme;
  const done = item.status === 'done';
  const retained = (done || archived) && hasDraftText(draft);
  const needsYou = !archived && waiting(item);
  const answered = item.response !== null;
  const state = done ? 'Completed' : needsYou ? 'Waiting for you' : answered ? 'Answered' : isBlocked ? 'Blocked' : 'Open';
  const marker = done || answered ? colors.statusSuccess : needsYou || isBlocked ? colors.statusWarning : colors.accent;
  const owner = item.assignee === 'user' ? 'You' : item.assignee === 'agent' ? 'Agent' : item.assignee ? `@${item.assignee}` : 'Unassigned';
  const ownerIcon = item.assignee === 'agent' ? 'Bot' : item.assignee ? 'UserRound' : 'CircleDashed';
  const valid = draft.length > 0 && text.safeParse(draft).success;
  const options = choices(item);
  const body = { color: colors.foreground, fontSize: theme.fontSize?.base ?? 14 };
  const meta = { color: colors.foregroundMuted, fontSize: theme.fontSize?.sm ?? 12 };
  function discard() {
    drafts.delete(item.id);
    setDraft('');
    onDiscard();
  }
  function send(action: 'respond' | 'comment') {
    submit?.(item, action, draft, () => setDraft(current => current === draft ? '' : current));
  }
  return <View style={{ borderColor: colors.border, borderTopWidth: divided ? StyleSheet.hairlineWidth : 0 }}>
    <View style={[styles.row, { borderLeftColor: archived ? colors.border : marker }]}>
      <Pressable accessibilityRole="button" accessibilityState={{ expanded }} onPress={() => setExpanded(!expanded)}
        style={({ pressed }) => [styles.rowButton, pressed && { backgroundColor: colors.surface2 }]}>
        <View style={styles.titleRow}>
          <Icon name={expanded ? 'ChevronDown' : 'ChevronRight'} size={14} color={colors.foregroundMuted} />
          <Text style={[body, styles.itemTitle, done && { color: colors.foregroundMuted }]}>{item.title}</Text>
        </View>
        <View style={styles.wrap}>
          <Pill theme={theme} label={state} icon={done ? 'Check' : undefined} marker={marker} />
          <Pill theme={theme} label={owner} icon={ownerIcon} marker={item.assignee === 'user' ? colors.accent : undefined} />
          {!expanded && retained && <Pill theme={theme} label="Unsent draft" marker={colors.statusWarning} />}
          {isBlocked && state !== 'Blocked' && <Pill theme={theme} label="Blocked" marker={colors.statusWarning} />}
        </View>
        <Text style={meta}>{item.type} · {item.id}{item.comments.length > 0 ? ` · ${item.comments.length} ${item.comments.length === 1 ? 'comment' : 'comments'}` : ''}</Text>
      </Pressable>
      {expanded && <View style={[styles.details, { borderColor: colors.border }]}>
        {item.detail !== null && <Text selectable style={body}>{item.detail}</Text>}
        {item.parent && <Text style={meta}>Parent: {item.parent}</Text>}
        {item.depends_on.length > 0 && <Text style={meta}>Depends on: {item.depends_on.join(', ')}</Text>}
        {item.comments.map((note, index) => <Text selectable key={index} style={body}>{note.actor}: {note.text}</Text>)}
        {item.response !== null && <Text selectable style={body}>Response: {item.response}</Text>}
        {item.resolution !== null && <Text selectable style={body}>Resolution: {item.resolution}</Text>}
        {done || archived ? (retained && <>
          <Text selectable style={body}>Unsent draft: {draft}</Text>
          <Button theme={theme} label="Discard draft" disabled={false} onPress={discard} />
        </>) : <>
          {options.length > 0 && <View style={styles.wrap}>
            {options.map(([label, value], index) => <Button key={index} label={label} theme={theme}
              selected={item.response === value} disabled={!submit}
              onPress={() => submit?.(item, 'choice', value)} />)}
          </View>}
          <TextInput accessibilityLabel={`Answer or comment for ${item.id}`} placeholder="Answer or comment"
            placeholderTextColor={colors.foregroundMuted} value={draft} onChangeText={setDraft} multiline
            style={[styles.input, body, { backgroundColor: colors.surface0, borderColor: colors.border }]} />
          {!!draft && !valid && <Text style={meta}>Enter up to {MAX_TEXT_CODE_POINTS.toLocaleString('en-US')} characters. Use non-blank text without unsupported characters.</Text>}
          <View style={styles.wrap}>
            <Button theme={theme} label="Respond" disabled={!valid || !submit} onPress={() => send('respond')} />
            <Button theme={theme} label="Comment" disabled={!valid || !submit} onPress={() => send('comment')} />
          </View>
        </>}
      </View>}
    </View>
  </View>;
}

function ListSection({ list, theme, allItems, submit, drafts }: {
  list: CheckList; theme: PluginTheme; allItems: Map<string, CheckItem>; submit?: Submit; drafts: Map<string, string>;
}) {
  const [, repartition] = React.useReducer(n => n + 1, 0);
  const [showCompleted, setShowCompleted] = React.useState(false);
  const { colors, fontSize } = theme;
  const counts = progress(list);
  const { visible, folded } = partitionItems(list.items, drafts);
  const group = { borderColor: colors.border, backgroundColor: colors.surface1 };
  function row(item: CheckItem, index: number) {
    return <Card key={item.id} item={item} archived={list.archived} drafts={drafts} onDiscard={repartition} divided={index > 0}
      isBlocked={blocked(item, allItems)} theme={theme} submit={submit} />;
  }
  return <View style={styles.section}>
    <View style={styles.heading}>
      <Text accessibilityRole="header" style={{ flexShrink: 1, color: colors.foreground, fontSize: fontSize?.lg ?? 16, fontWeight: '600' }}>{list.title}</Text>
      <Text style={{ color: colors.foregroundMuted, fontSize: fontSize?.sm ?? 12 }}>{list.prefix}</Text>
    </View>
    <View style={styles.wrap}>
      <Pill theme={theme} label={`${counts.done} of ${counts.total} completed`} icon="Check" />
      {counts.waiting > 0 && <Pill theme={theme} label={`${counts.waiting} waiting for you`} marker={colors.statusWarning} />}
      {list.archived && <Pill theme={theme} label="Archived · read-only" icon="Archive" />}
    </View>
    <View style={[styles.group, group]}>
      {visible.length ? visible.map(row) : <Text style={{ color: colors.foregroundMuted, fontSize: fontSize?.base ?? 14, padding: 10 }}>
        {folded.length ? 'No open items.' : 'No items yet.'}
      </Text>}
      {folded.length > 0 && <>
        <Pressable accessibilityRole="button" accessibilityState={{ expanded: showCompleted }}
          onPress={() => setShowCompleted(!showCompleted)}
          style={({ pressed }) => [styles.completed, { borderColor: colors.border }, pressed && { backgroundColor: colors.surface2 }]}>
          <Icon name={showCompleted ? 'ChevronDown' : 'ChevronRight'} size={14} color={colors.foregroundMuted} />
          <Text style={{ flexShrink: 1, color: colors.foregroundMuted, fontSize: fontSize?.base ?? 14 }}>Completed ({folded.length})</Text>
        </Pressable>
        {showCompleted && folded.map((item, index) => row(item, index + visible.length + 1))}
      </>}
    </View>
  </View>;
}

export function Checks({ state, theme, drafts }: {
  state: ViewState; theme: PluginTheme; drafts: Map<string, string>;
}) {
  const { lists, submit, notice, error } = state;
  const items = new Map(lists?.flatMap(list => list.items.map(item => [item.id, item] as const)));
  const { colors, fontSize } = theme;
  const banner = { color: colors.foregroundMuted, fontSize: fontSize?.base ?? 14, padding: 10 };
  return <View style={{ flex: 1 }}>
    {error && <Text accessibilityRole="alert" style={banner}>{error}{lists && ' Showing stale data.'} Retrying.</Text>}
    {notice && <Text accessibilityLiveRegion="polite" style={banner}>{notice}</Text>}
    {!submit && !error && !notice && <Text style={banner}>{lists ? 'Refreshing stale data…' : 'Loading checks…'}</Text>}
    <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={styles.scroll}>
      {lists?.length === 0 && <View style={[styles.group, { borderColor: colors.border, backgroundColor: colors.surface1 }]}>
        <Text style={banner}>No checklists yet.</Text>
      </View>}
      {lists?.slice().sort((a, b) => Number(a.archived) - Number(b.archived) || a.title.localeCompare(b.title)).map(list =>
        <ListSection key={list.prefix} list={list} allItems={items} theme={theme} submit={submit} drafts={drafts} />)}
    </ScrollView>
  </View>;
}

const styles = StyleSheet.create({
  scroll: { paddingHorizontal: 12, paddingVertical: 12, gap: 18 },
  section: { gap: 8 },
  heading: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'baseline', gap: 6 },
  group: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 8, overflow: 'hidden' },
  wrap: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: 5 },
  pill: { maxWidth: '100%', flexDirection: 'row', alignItems: 'center', gap: 4, borderWidth: StyleSheet.hairlineWidth,
    borderRadius: 100, paddingHorizontal: 7, paddingVertical: 3 },
  dot: { width: 6, height: 6, borderRadius: 3 },
  button: { maxWidth: '100%', borderWidth: 1, borderRadius: 100, paddingHorizontal: 11, paddingVertical: 7 },
  row: { borderLeftWidth: 3 },
  rowButton: { padding: 10, gap: 6 },
  titleRow: { flexDirection: 'row', alignItems: 'flex-start', gap: 6 },
  itemTitle: { flex: 1, fontWeight: '500' },
  details: { borderTopWidth: StyleSheet.hairlineWidth, padding: 10, gap: 8 },
  input: { minHeight: 52, borderWidth: 1, borderRadius: 8, padding: 8 },
  completed: { flexDirection: 'row', alignItems: 'center', gap: 6, padding: 10, borderTopWidth: StyleSheet.hairlineWidth },
});
