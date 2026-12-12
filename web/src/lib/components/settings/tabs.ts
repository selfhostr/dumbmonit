/**
 * Settings are split into a few tabs, each its own URL (`/settings/account`,
 * `/settings/system`, …). Sections keep their historical anchor ids, so an old
 * `/settings#agents` link is sent to the tab that holds it now.
 */
import { m } from '#lib/paraglide/messages.js';

export type SettingsTab = 'account' | 'team' | 'monitoring' | 'notifications' | 'wall' | 'system';

export const DEFAULT_TAB: SettingsTab = 'account';

export const TAB_IDS: readonly SettingsTab[] = ['account', 'team', 'monitoring', 'notifications', 'wall', 'system'];

/** Which tab holds each section (by its anchor id). */
export const SECTION_TAB: Record<string, SettingsTab> = {
	// The instance's name and time zone moved from the former General tab to System.
	general: 'system',
	// Former anchor of the Homelab / Enterprise choice.
	'product-mode': 'system',
	'setup-wizard': 'system',
	modules: 'system',
	'oncall-schedules': 'system',
	appearance: 'account',
	accent: 'system',
	security: 'account',
	push: 'account',
	'mobile-app': 'account',
	'my-notifications': 'account',
	users: 'team',
	roles: 'team',
	invitations: 'team',
	sso: 'team',
	teams: 'team',
	clients: 'team',
	saml: 'team',
	scim: 'team',
	audit: 'team',
	agents: 'monitoring',
	'relay-groups': 'monitoring',
	packs: 'monitoring',
	telegraf: 'monitoring',
	'security-score': 'monitoring',
	locations: 'monitoring',
	variables: 'monitoring',
	'value-maps': 'monitoring',
	notifications: 'notifications',
	'notifications-channels': 'notifications',
	'notifications-policy': 'notifications',
	'email-server': 'notifications',
	'quiet-hours': 'notifications',
	wall: 'wall',
	// Former anchors of the wall's news and widgets.
	news: 'wall',
	widgets: 'wall',
	backup: 'system',
	'config-files': 'system',
	'self-monitoring': 'system',
	logs: 'system',
	'trap-users': 'system',
	flows: 'system',
	https: 'system',
	ports: 'system',
	storage: 'system',
	database: 'system',
	assistant: 'system',
	about: 'system'
};

/**
 * Sections that used to live in Settings, and where they went: status pages
 * and announcements to `/status`, the SLA export to its tab of `/status` and the
 * scheduled reports to `/status?tab=reports`. An old `/settings/...#anchor` link follows them.
 */
export const MOVED: Record<string, string> = {
	status: '/status',
	'status-pages': '/status',
	incidents: '/status#incidents',
	reports: '/status?tab=reports',
	'reports-sla': '/status?tab=sla'
};

export function isTab(value: string | undefined): value is SettingsTab {
	return !!value && (TAB_IDS as readonly string[]).includes(value);
}

export function tabLabel(tab: SettingsTab): string {
	switch (tab) {
		case 'account':
			return m.settings_tab_account();
		case 'team':
			return m.settings_tab_team();
		case 'monitoring':
			return m.settings_tab_monitoring();
		case 'notifications':
			return m.settings_tab_notifications();
		case 'wall':
			return m.settings_tab_wall();
		case 'system':
			return m.settings_tab_system();
	}
}

export interface SearchEntry {
	/** Section anchor id. */
	id: string;
	tab: SettingsTab;
	label: string;
	/** Extra words a reader might type, in the current language. */
	keywords: string;
}

/** Every section a reader can search for, in the current language. */
export function searchIndex(): SearchEntry[] {
	const entry = (id: string, label: string, keywords: string): SearchEntry => ({
		id,
		tab: SECTION_TAB[id],
		label,
		keywords
	});
	return [
		entry('general', m.settings_general_instance_title(), m.settings_search_kw_instance()),
		entry('modules', m.settings_modules_title(), m.settings_modules_search_kw()),
		entry('oncall-schedules', m.settings_oncall_title(), m.settings_oncall_text()),
		entry('appearance', m['settings.section.appearance'](), m.settings_search_kw_appearance()),
		entry('security', m['settings.section.security'](), m.settings_search_kw_security()),
		entry('push', m.settings_nav_push(), m.settings_search_kw_push()),
		entry('mobile-app', m.mobile_app_section_title(), m.mobile_app_search_kw()),
		entry('my-notifications', m.w6accounts_mine_title(), m.w6accounts_mine_search_kw()),
		entry('users', m['settings.section.users'](), m.settings_search_kw_users()),
		entry('roles', m.w6roles_section_title(), m.w6roles_section_search_kw()),
		entry('invitations', m.w6accounts_invites_title(), m.w6accounts_invites_search_kw()),
		entry('sso', m['settings.section.sso'](), m.settings_search_kw_sso()),
		entry('teams', m.settings_teams_title(), m.settings_teams_search_kw()),
		entry('clients', m.settings_clients_title(), m.settings_clients_search_kw()),
		entry('saml', m.settings_saml_title(), m.settings_saml_search_kw()),
		entry('scim', m.settings_scim_title(), m.settings_scim_search_kw()),
		entry('agents', m['settings.section.agents'](), m.settings_search_kw_agents()),
		entry('packs', m['settings.section.packs'](), m.settings_search_kw_packs()),
		entry('security-score', m.settings_security_score_title(), m.settings_security_score_hint()),
		entry('locations', m.locations_title(), m.settings_search_kw_locations()),
		entry('variables', m.settings_variables_title(), m.settings_variables_search_kw()),
		entry('value-maps', m.settings_valuemaps_title(), m.settings_valuemaps_search_kw()),
		entry('notifications-channels', m.notifications_channels_title(), m.settings_search_kw_notifications()),
		entry('notifications-policy', m.notifications_policy_title(), m.settings_search_kw_policy()),
		entry('email-server', m.settings_mail_title(), m.settings_mail_search_kw()),
		entry('wall', m.settings_appearance_wall_title(), m.settings_search_kw_wall()),
		entry('backup', m['settings.section.backup'](), m.settings_search_kw_backup()),
		entry('config-files', m.settings_config_title(), m.settings_config_search_kw()),
		entry('self-monitoring', m.settings_selfmon_title(), m.settings_search_kw_selfmon()),
		entry('logs', m.settings_logs_title(), m.settings_logs_search_kw()),
		entry('trap-users', m.settings_trapusers_title(), m.settings_trapusers_search_kw()),
		entry('https', m.settings_https_title(), m.settings_https_search_kw()),
		entry('ports', m.settings_ports_title(), m.settings_ports_search_kw()),
		entry('storage', m.storage_title(), m.storage_search_kw()),
		entry('database', m.database_title(), m.database_search_kw()),
		entry('assistant', m['settings.section.assistant'](), m.settings_search_kw_assistant()),
		entry('about', m['settings.section.about'](), m.settings_search_kw_about())
	];
}

/** Lower case, accents dropped: "Sécurité" matches "securite". */
export function fold(text: string): string {
	return text
		.normalize('NFD')
		.replace(/\p{M}/gu, '')
		.toLowerCase();
}

/** Entries whose label, tab or keywords contain every word typed. */
export function searchSettings(entries: SearchEntry[], query: string): SearchEntry[] {
	const words = fold(query).split(/\s+/).filter(Boolean);
	if (words.length === 0) return [];
	return entries.filter((e) => {
		const hay = fold(`${e.label} ${tabLabel(e.tab)} ${e.keywords}`);
		return words.every((w) => hay.includes(w));
	});
}
