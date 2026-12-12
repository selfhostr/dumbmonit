import { useState } from 'react';
import { View } from 'react-native';
import * as WebBrowser from 'expo-web-browser';
import { createStatusPage, deleteStatusPage, updateStatusPage, type StatusPage, type StatusPagePayload } from '../api';
import { m } from '../i18n/messages';
import { useServers } from '../session/hooks';
import { space } from '../theme';
import { AppText, Button, SwitchRow, TextField } from '../ui';
import { confirmAction, EditorHeader, EditorScroll, useGuard, type EditorProps } from './resource';

export interface PageDraft {
  title: string;
  description: string;
  published: boolean;
  showCalendar: boolean;
  showLatency: boolean;
  footer: string;
}

export function pageDraft(page: StatusPage | null): PageDraft {
  return page
    ? { title: page.title, description: page.description, published: page.published, showCalendar: page.show_calendar, showLatency: page.show_latency, footer: page.footer_text }
    : { title: '', description: '', published: false, showCalendar: true, showLatency: false, footer: '' };
}

/** Only the basic fields: everything else is omitted, so the server keeps it. */
export function pagePayload(draft: PageDraft): StatusPagePayload {
  return {
    title: draft.title.trim(),
    description: draft.description.trim(),
    published: draft.published,
    show_calendar: draft.showCalendar,
    show_latency: draft.showLatency,
    footer_text: draft.footer.trim()
  };
}

/** Public address of a page: the server's `/s/<slug>`. */
export function publicUrl(baseUrl: string, page: StatusPage): string {
  return `${baseUrl.replace(/\/+$/, '')}/s/${encodeURIComponent(page.slug)}`;
}

export function StatusPageEditor({ item, onSaved, onRemoved }: EditorProps<StatusPage>) {
  const { active } = useServers();
  const [draft, setDraft] = useState<PageDraft>(() => pageDraft(item));
  const [submitted, setSubmitted] = useState(false);
  const guard = useGuard();
  const patch = (change: Partial<PageDraft>) => setDraft((current) => ({ ...current, ...change }));

  const save = async () => {
    setSubmitted(true);
    if (!draft.title.trim()) return;
    const ok = await guard.run(async () => {
      if (item) await updateStatusPage(item.id, pagePayload(draft));
      else await createStatusPage(pagePayload(draft));
    });
    if (ok) onSaved();
  };

  const remove = async () => {
    if (!item) return;
    if (!(await confirmAction(m.mobile_manage_delete_title({ name: item.title }), m.mobile_manage_delete_page_body(), m.mobile_manage_delete()))) return;
    const ok = await guard.run(() => deleteStatusPage(item.id));
    if (ok) onRemoved();
  };

  return (
    <EditorScroll>
      <EditorHeader title={item ? item.title : m.mobile_manage_page_new()} error={guard.error} />
      <TextField
        label={`${m.mobile_manage_title_field()} *`}
        value={draft.title}
        onChangeText={(title) => patch({ title })}
        autoCapitalize="sentences"
        error={submitted && !draft.title.trim() ? m.mobile_manage_err_required({ label: m.mobile_manage_title_field() }) : null}
      />
      <TextField label={m.mobile_manage_description()} value={draft.description} onChangeText={(description) => patch({ description })} autoCapitalize="sentences" multiline style={{ minHeight: 88, textAlignVertical: 'top', paddingTop: space.sm }} />
      <TextField label={m.mobile_manage_page_footer()} value={draft.footer} onChangeText={(footer) => patch({ footer })} autoCapitalize="sentences" />
      <SwitchRow label={m.mobile_manage_page_published()} hint={item ? undefined : m.mobile_manage_page_published_hint()} value={draft.published} onValueChange={(published) => patch({ published })} />
      <SwitchRow label={m.mobile_manage_page_calendar()} value={draft.showCalendar} onValueChange={(showCalendar) => patch({ showCalendar })} />
      <SwitchRow label={m.mobile_manage_page_latency()} value={draft.showLatency} onValueChange={(showLatency) => patch({ showLatency })} />
      {item ? (
        <AppText variant="caption" muted>
          {m.mobile_manage_page_services({ count: item.items.length })}
        </AppText>
      ) : null}
      <View style={{ gap: space.sm, marginTop: space.md }}>
        <Button label={item ? m.mobile_manage_save() : m.mobile_manage_create()} onPress={() => void save()} busy={guard.busy} />
        {item && active ? (
          <Button label={m.mobile_manage_page_open()} variant="secondary" onPress={() => void WebBrowser.openBrowserAsync(publicUrl(active.baseUrl, item))} disabled={guard.busy || !item.published} />
        ) : null}
        {item && !item.published ? (
          <AppText variant="caption" muted>
            {m.mobile_manage_page_unpublished()}
          </AppText>
        ) : null}
        {item ? <Button label={m.mobile_manage_delete()} variant="danger" onPress={() => void remove()} disabled={guard.busy} /> : null}
      </View>
    </EditorScroll>
  );
}
