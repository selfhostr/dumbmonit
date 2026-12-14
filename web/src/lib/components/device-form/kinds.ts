import { m } from '#lib/paraglide/messages.js';
import { kindLabel } from '#lib/kind-label.js';
/**
 * Presentation knowledge about collector kinds.
 *
 * The list of kinds itself comes from the server; only the icon, the
 * grouping, the search words and the shortcuts into the agent are decided
 * here, with a neutral fallback for a kind this build does not know.
 */
import type { Icon as LucideIcon } from 'lucide-svelte';
import {
	Antenna,
	Building2,
	Container,
	DatabaseBackup,
	Disc3,
	Layers,
	PackageCheck,
	Thermometer,
	Cog,
	Archive,
	AtSign,
	Boxes,
	BrickWall,
	Cable,
	Cpu,
	Database,
	Globe,
	HardDrive,
	HeartPulse,
	LayoutGrid,
	Mail,
	MailCheck,
	Network,
	Plug,
	Radio,
	Gauge,
	Server,
	ServerCog,
	ShieldCheck,
	ChartLine,
	Logs,
	ScrollText,
	Cloud,
	Images,
	FileText,
	FileCode,
	Film,
	Tv,
	GitBranch,
	GitFork,
	ShieldBan,
	BatteryCharging,
	Router,
	House,
	DatabaseZap,
	Leaf,
	Inbox,
	ShieldAlert,
	ShipWheel,
	ArchiveRestore,
	Waypoints,
	Route,
	Split,
	CalendarClock,
	BrickWallFire,
	BrickWallShield,
	CloudBackup,
	RadioTower,
	Clock,
	FileDiff,
	PanelsTopLeft,
	MailX,
	AppWindow,
	ListChecks,
	ListX,
	Mailbox,
	Send,
	Terminal,
	KeyRound,
	Workflow,
	Wifi,
	CloudCog,
	GlobeLock
} from 'lucide-svelte';
import type { CollectorInfo } from '#lib/api/index.js';
import { CATEGORY_IDS, categoryOf, needsLogin, rankInCategory, type CategoryId, type Filterable } from './categories';
import { AGENT_SERVICE_KIND } from '#lib/components/devices/agent/services.js';

const KIND_ICON: Record<string, typeof LucideIcon> = {
	snmp: Network,
	proxmox: Boxes,
	pbs: Archive,
	synology: HardDrive,
	agent: Cpu,
	agent_service: Layers,
	agent_script: FileCode,
	http: Globe,
	tcp: Plug,
	dns: AtSign,
	ping: Radio,
	tls: ShieldCheck,
	ntp: Clock,
	smtp: Mail,
	postgres: Database,
	mysql: Database,
	mqtt: Antenna,
	websocket: Cable,
	udp: Send,
	ssh: Terminal,
	imap: Inbox,
	pop3: Mailbox,
	push: HeartPulse,
	pdm: LayoutGrid,
	pmg: MailCheck,
	opnsense: BrickWall,
	truenas: HardDrive,
	redfish: ServerCog,
	ipmi: ServerCog,
	mdaemon: Mail,
	securitygateway: MailCheck,
	victoriametrics: ChartLine,
	victorialogs: ScrollText,
	loki: Logs,
	graylog: ScrollText,
	nextcloud: Cloud,
	immich: Images,
	paperless: FileText,
	papra: FileText,
	jellyfin: Film,
	plex: Tv,
	gitlab: GitBranch,
	forgejo: GitFork,
	sonarr: Tv,
	radarr: Film,
	lidarr: Disc3,
	prowlarr: Waypoints,
	qbittorrent: Cloud,
	frigate: Radio,
	unifiprotect: Radio,
	shelly_plug: Plug,
	speedtest_tracker: Gauge,
	node_exporter: Cpu,
	meraki: Router,
	paloalto: BrickWallShield,
	sonicwall: BrickWallShield,
	keycloak: ShieldCheck,
	authentik: ShieldCheck,
	vaultwarden: Archive,
	mailcow: Mail,
	pihole: ShieldBan,
	adguard: ShieldBan,
	nut: BatteryCharging,
	mikrotik: Router,
	unifi: Router,
	homeassistant: House,
	vsphere: Layers,
	hyperv: Layers,
	xcpng: Layers,
	nutanix: Layers,
	redis: DatabaseZap,
	mongodb: Leaf,
	rabbitmq: Inbox,
	mssql: Database,
	oracle: Database,
	elasticsearch: DatabaseZap,
	influxdb: Database,
	kafka: Workflow,
	crowdsec: ShieldAlert,
	traefik: Waypoints,
	caddy: Route,
	prometheus: ChartLine,
	otlp: Antenna,
	telegraf: Antenna,
	nginx: Route,
	apache: Route,
	openvpn: Cable,
	npm: Split,
	domain: CalendarClock,
	provider: CloudCog,
	mail_blacklist: MailX,
	ip_blacklist: ListX,
	kubernetes: ShipWheel,
	activedirectory: Building2,
	pfsense: BrickWallFire,
	unraid: HardDrive,
	veeam: CloudBackup,
	winrm: Cpu,
	kopia: CloudBackup,
	duplicati: CloudBackup,
	tailscale: Network,
	m365: Mail,
	entra: KeyRound,
	azure: CloudCog,
	aws: CloudCog,
	gcp: CloudCog,
	cloudflare: GlobeLock,
	hetzner: Server,
	ovh: Server,
	infomaniak: Cloud,
	fortigate: BrickWallShield,
	omada: Antenna,
	sophos: ShieldCheck,
	arubacentral: Wifi,
	qnap: HardDrive,
	ceph: Database,
	minio: Archive,
	website: PanelsTopLeft,
	webchange: FileDiff,
	netconfig: FileDiff,
	snmp_oid: Gauge,
	radius: KeyRound,
	grpc: Workflow,
	http_steps: ListChecks,
	browser: AppWindow
};

export function kindIcon(kind: string): typeof LucideIcon {
	return KIND_ICON[kind] ?? Server;
}

/**
 * Words people type that the label does not contain. The search also reads
 * the label, the kind, the summary, the examples and the group title, so a
 * kind this build does not know is still found by its own words.
 */
const KIND_KEYWORDS: Record<string, string> = {
	netconfig: 'configuration backup config running-config oxidized rancid diff cisco juniper aruba fortigate mikrotik switch router firewall ssh',
	snmp: 'switch router nas ups printer access point wifi firewall network hardware mikrotik unifi cisco',
	proxmox: 'pve hypervisor virtual machine vm lxc container cluster virtualization',
	pbs: 'backup datastore proxmox',
	pdm: 'proxmox console cluster federation',
	pmg: 'mail email spam antivirus proxmox gateway',
	synology: 'nas storage diskstation backup hyper backup raid',
	truenas: 'nas zfs storage pool backup replication snapshot',
	opnsense: 'firewall router gateway vpn wireguard dhcp',
	ipmi: 'ipmi bmc rmcp lan baseboard management controller sensors fan psu power temperature sel hardware server',
	redfish: 'bmc idrac ilo ipmi xclarity hardware fan psu power supply server',
	mdaemon: 'mail email server smtp imap pop3 webmail worldclient windows mdaemon',
	securitygateway: 'mail email gateway spam antivirus quarantine smtp mdaemon windows',
	victoriametrics: 'metrics tsdb time series prometheus remote write vmagent observability monitoring',
	victorialogs: 'logs log server observability monitoring syslog',
	loki: 'logs log server grafana promtail alloy observability monitoring',
	graylog: 'logs log server syslog gelf opensearch elasticsearch siem observability monitoring',
	nextcloud: 'cloud files sync owncloud office calendar contacts php self-hosted app',
	immich: 'photos pictures videos gallery google photos backup self-hosted app',
	paperless: 'documents paperless-ngx scan ocr archive pdf self-hosted app',
	papra: 'documents papra archive ocr pdf self-hosted app',
	jellyfin: 'media server movies tv shows music streaming emby transcode self-hosted app',
	plex: 'media server movies tv shows music streaming transcode pms self-hosted app',
	gitlab: 'forge source control git ci cd pipeline sidekiq runner self-hosted app devops',
	forgejo: 'forge gitea source control git self-hosted app devops actions runner',
	sonarr: 'tv series shows pvr arr usenet torrent download self-hosted app',
	radarr: 'movies films pvr arr usenet torrent download self-hosted app',
	lidarr: 'music albums artists pvr arr usenet torrent download self-hosted app',
	prowlarr: 'indexers trackers usenet torrent arr proxy search self-hosted app',
	qbittorrent: 'torrent bittorrent download client seeding webui self-hosted app',
	frigate: 'cameras nvr video surveillance cctv object detection coral tpu rtsp self-hosted app',
	keycloak: 'identity sso oidc saml login realm iam authentication self-hosted app',
	authentik: 'identity sso oidc saml ldap login outpost iam authentication self-hosted app',
	vaultwarden: 'bitwarden passwords password manager vault self-hosted app',
	mailcow: 'mail email server dockerized postfix dovecot sogo rspamd mailboxes queue quota self-hosted',
	pihole: 'dns ad blocker adblock blocklist gravity ftl dhcp sinkhole privacy',
	adguard: 'dns ad blocker adblock blocklist filter adguardhome doh dot dhcp sinkhole privacy',
	nut: 'ups battery power outage upsd upsc network ups tools apc eaton cyberpower synology',
	mikrotik: 'router routeros routerboard chr switch crs hap wireless firewall network',
	unifi: 'ubiquiti wifi access point ap switch gateway udm dream machine cloud key controller network',
	homeassistant: 'home assistant hass smart home zigbee z-wave iot automation battery sensors',
	shelly_plug: 'smart plug relay power energy watt consumption iot shelly plus pro gen3',
	unifiprotect: 'cameras nvr video surveillance cctv ubiquiti unvr cloud key protect recording',
	speedtest_tracker: 'internet speed bandwidth download upload ping jitter isp ookla self-hosted app',
	node_exporter: 'linux host prometheus exporter cpu memory disk filesystem load server',
	meraki: 'cisco cloud dashboard switch access point wifi firewall sd-wan uplink license',
	paloalto: 'firewall pan-os palo alto networks ngfw ha vpn gateway license',
	sonicwall: 'firewall sonicos gateway vpn interfaces'
	hyperv: 'microsoft hyper-v hyperv windows server hypervisor virtual machine vm checkpoint snapshot replica replication integration services winrm wmi',
	vsphere: 'vmware esxi vcenter hypervisor virtual machine vm datastore',
	xcpng: 'xcp-ng xcpng xen xenserver citrix hypervisor xapi xen orchestra pool virtual machine vm storage repository sr',
	nutanix: 'nutanix ahv prism central element hci hyperconverged hypervisor cluster virtual machine vm storage container',
	redis: 'redis valkey keydb cache key value in-memory database db replication',
	mongodb: 'mongo database db nosql document replica set wiredtiger',
	rabbitmq: 'rabbit amqp mqtt message broker queue messaging erlang',
	mssql: 'sql server microsoft mssql tds database db always on availability group agent job',
	oracle: 'oracle database db ords rest tablespace data guard dataguard rman sql',
	elasticsearch: 'elasticsearch opensearch elastic search index shard cluster elk kibana lucene',
	influxdb: 'influx influxdb time series tsdb metrics telegraf flux database db',
	kafka: 'kafka redpanda confluent event streaming broker topic partition consumer group lag message',
	crowdsec: 'security ips ids bouncer ban firewall fail2ban intrusion attack blocklist',
	traefik: 'reverse proxy router load balancer ingress docker kubernetes certificate acme lets encrypt 502 503',
	caddy: 'reverse proxy web server upstream load balancer certificate acme lets encrypt 502 503',
	prometheus: 'prometheus exporter metrics node_exporter windows_exporter cadvisor blackbox scrape openmetrics grafana',
	otlp: 'opentelemetry otel otlp collector traces metrics logs telemetry push instrumentation sdk',
	telegraf: 'telegraf influxdb line protocol tig stack agent metrics push host cpu memory disk',
	nginx: 'web server reverse proxy stub_status nginx plus upstream connections requests',
	apache: 'web server httpd apache2 mod_status workers scoreboard busy idle lamp',
	openvpn: 'vpn tunnel openvpn easy-rsa tap tun client server certificate ovpn remote access site-to-site management interface',
	npm: 'nginx proxy manager reverse proxy hosts certificate lets encrypt ssl jc21',
	provider: 'provider third-party vendor saas status page statuspage atlassian cloudflare github aws health outage incident degraded dependency upstream rss',
	domain: 'domain name registration expiry expiration renew registrar whois rdap hold',
	mail_blacklist: 'blacklist blocklist dnsbl rbl spamhaus barracuda spamcop spam reputation deliverability mail email smtp mx gmail outlook hotmail yahoo delist ptr rdns spf dmarc',
	ip_blacklist: 'blacklist blocklist dnsbl rbl spamhaus barracuda spamcop spam reputation ip range cidr subnet block delist',
	kubernetes: 'k8s k3s k0s microk8s talos rke2 cluster container orchestration pod node deployment helm',
	activedirectory: 'ad active directory ldap ldaps windows domain controller dc kerberos krbtgt fsmo samba group policy laps',
	pfsense: 'firewall router gateway vpn openvpn ipsec dhcp netgate pfsense plus multi wan failover',
	unraid: 'nas array parity disk cache pool docker vm storage lime technology tower',
	winrm: 'windows server wmi wql winrm ws-management agentless without agent remote management ntlm services event log cpu memory disk uptime',
	veeam: 'backup replication vbr job restore point repository vmware hyper-v agent windows',
	kopia: 'backup snapshot deduplication encrypted repository source restic borg self-hosted',
	duplicati: 'backup encrypted cloud storage backblaze b2 s3 webdav ftp job schedule restore self-hosted',
	tailscale: 'vpn wireguard mesh tailnet headscale subnet router exit node zero trust remote access',
	m365: 'microsoft office 365 microsoft365 graph exchange online teams sharepoint onedrive licenses licences service health incident risky users saas',
	entra: 'azure ad active directory microsoft entra id app registration secret certificate expiry mfa ad connect sync hybrid identity',
	azure: 'microsoft azure monitor resource health vm virtual machine subscription service principal alerts cloud',
	gcp: 'google cloud platform gcp compute engine gce cloud sql monitoring stackdriver service account project vm cloud',
	aws: 'amazon web services cloudwatch ec2 rds alarms status check sigv4 iam cloud',
	cloudflare: 'cdn dns zone tunnel cloudflared certificate waf load balancer analytics 5xx zero trust',
	hetzner: 'hetzner cloud vps server volume backup snapshot cpu cloud hosting',
	ovh: 'ovhcloud ovh vps dedicated server bare metal maintenance incident cloud hosting',
	infomaniak: 'infomaniak swiss hosting web mail kdrive product domain expiry cloud',
	fortigate: 'fortinet fortios firewall utm ngfw ipsec vpn sd-wan ha cluster fortiguard',
	sophos: 'sophos xg xgs sfos firewall utm ipsec vpn',
	omada: 'tp-link tplink omada eap access point wifi switch gateway er605 oc200 oc300 sdn controller',
	arubacentral: 'aruba hpe central greenlake wifi wi-fi wireless access point ap switch gateway cloud instant on',
	qnap: 'nas qts quts hero storage raid volume disk smart snapshot backup',
	ceph: 'storage cluster osd pg pool mon mgr rados rbd cephfs object block distributed proxmox rook',
	minio: 'object storage s3 bucket erasure prometheus metrics distributed',
	agent: 'linux windows macos mac freebsd raspberry pi server pc desktop laptop vm cpu memory ram disk network install',
	http: 'website web site url api https page endpoint uptime',
	tcp: 'port ssh smb nfs share game server socket',
	dns: 'domain name resolve record',
	ping: 'icmp host latency reachable packet loss',
	tls: 'ssl certificate https expiry expiration',
	ntp: 'time clock sync chrony ntpd stratum offset leap second sntp',
	smtp: 'mail email relay postfix',
	postgres: 'database db sql postgresql',
	mysql: 'database db sql mariadb',
	mqtt: 'iot broker home assistant zigbee mosquitto',
	websocket: 'ws socket realtime',
	udp: 'datagram port game voip syslog wireguard',
	ssh: 'terminal shell sshd openssh host key fingerprint remote login',
	imap: 'mail email mailbox dovecot inbox imaps',
	pop3: 'mail email mailbox dovecot pop pops',
	push: 'heartbeat cron job script backup scheduled task dead man switch',
	agent_script: 'script nagios plugin icinga naemon check_disk check_http check_mysql custom command powershell bash',
	snmp_oid: 'snmp oid mib sensor temperature humidity ups battery value threshold',
	radius: 'aaa authentication login freeradius nps 802.1x wpa enterprise wifi vpn eap access-request',
	grpc: 'rpc protobuf health check http2 microservice etcd envoy istio mesh',
	http_steps: 'scenario journey flow multi step login session cookie token api transaction synthetic browser checkly',
	browser: 'browser playwright chromium selenium synthetic journey scenario login click form javascript spa end to end e2e screenshot checkly'
};

/**
 * What the agent reports once installed, each as its own entry: nobody looks
 * for "Docker containers" under "Server with agent". Every one of them leads
 * to the agent's install. Kept in line with
 * what `crates/agent/src/collect` really reads.
 */
export interface AgentFeature {
	id: string;
	label: string;
	summary: string;
	keywords: string;
	icon: typeof LucideIcon;
}

export const AGENT_FEATURES: AgentFeature[] = [
	{
		// Not something the agent reads on its own machine: relay mode
		// (`crates/agent/src/relay.rs`) runs this server's probes from the
		// agent's network. Listed here so "remote site" finds it.
		id: 'relay',
		label: m.deviceform_feature_relay_label(),
		summary: m.deviceform_feature_relay_summary(),
		keywords: 'relay remote site branch office second site client customer nat firewall vpn vps network probe proxy satellite outpost',
		icon: RadioTower
	},
	{
		// Not an install either: opens the group-policy deployment wizard, which
		// enrols every Windows server of a domain (`crates/api/src/api/ad_deploy.rs`).
		id: 'ad',
		label: m.deviceform_feature_ad_label(),
		summary: m.deviceform_feature_ad_summary(),
		keywords: 'active directory ad gpo group policy domain windows servers deploy fleet mass rollout script sysvol',
		icon: Building2
	},
	{
		id: 'docker',
		label: m.deviceform_feature_docker_label(),
		summary: m.deviceform_feature_docker_summary(),
		keywords: 'docker container compose image update restart portainer',
		icon: Container
	},
	{
		id: 'plakar',
		label: m.deviceform_feature_plakar_label(),
		summary: m.deviceform_feature_plakar_summary(),
		keywords: 'plakar backup snapshot kloset restore',
		icon: DatabaseBackup
	},
	{
		id: 'backups',
		label: m.deviceform_feature_backups_label(),
		summary: m.deviceform_feature_backups_summary(),
		keywords: 'restic borg borgbackup borgmatic backup snapshot archive repository repo',
		icon: ArchiveRestore
	},
	{
		id: 'wireguard',
		label: m.deviceform_feature_wireguard_label(),
		summary: m.deviceform_feature_wireguard_summary(),
		keywords: 'wireguard wg vpn tunnel peer handshake site-to-site wg-quick wg-easy',
		icon: Waypoints
	},
	{
		id: 'ipsec',
		label: m.deviceform_feature_ipsec_label(),
		summary: m.deviceform_feature_ipsec_summary(),
		keywords: 'ipsec strongswan swanctl vici tunnel ike child sa vpn site-to-site racoon libreswan',
		icon: Cable
	},
	{
		id: 'speedtest',
		label: m.deviceform_feature_speedtest_label(),
		summary: m.deviceform_feature_speedtest_summary(),
		keywords: 'speedtest speed test bandwidth throughput latency jitter librespeed cloudflare download upload isp line',
		icon: Gauge
	},
	{
		id: 'hyperv',
		label: m.deviceform_feature_hyperv_label(),
		summary: m.deviceform_feature_hyperv_summary(),
		keywords: 'hyper-v hyperv microsoft windows server virtualization virtual machine vm vhdx vmms host hypervisor',
		icon: Boxes
	},
	{
		id: 'services',
		label: m.deviceform_feature_services_label(),
		summary: m.deviceform_feature_services_summary(),
		keywords: 'service systemd systemctl unit daemon windows service launchd rc.d nginx sshd',
		icon: Cog
	},
	{
		id: 'disks',
		label: m.deviceform_feature_disks_label(),
		summary: m.deviceform_feature_disks_summary(),
		keywords: 'disk drive smart hdd ssd nvme health smartctl smartmontools wear',
		icon: Disc3
	},
	{
		id: 'zfs',
		label: m.deviceform_feature_zfs_label(),
		summary: m.deviceform_feature_zfs_summary(),
		keywords: 'zfs zpool pool scrub openzfs storage raid',
		icon: Layers
	},
	{
		id: 'sensors',
		label: m.deviceform_feature_sensors_label(),
		summary: m.deviceform_feature_sensors_summary(),
		keywords: 'temperature fan sensor hwmon heat cooling rpm',
		icon: Thermometer
	},
	{
		id: 'updates',
		label: m.deviceform_feature_updates_label(),
		summary: m.deviceform_feature_updates_summary(),
		keywords: 'update upgrade patch security reboot dnf apt selinux os',
		icon: PackageCheck
	}
];

export function agentFeature(id: string | null | undefined): AgentFeature | null {
	return AGENT_FEATURES.find((f) => f.id === id) ?? null;
}

/** One entry of the picker: a kind, or a shortcut into the agent. */
export interface KindChoice extends Filterable {
	/** Unique: the kind, or `agent:<feature>`. */
	id: string;
	/** The kind the choice selects. */
	kind: string;
	/** The agent feature it stands for, if any. */
	feature: string | null;
	label: string;
	summary: string;
	icon: typeof LucideIcon;
	/** Lower-case words the search matches against. */
	haystack: string;
}

export interface KindGroup {
	id: CategoryId;
	title: string;
	icon: typeof LucideIcon;
	choices: KindChoice[];
}

function fold(text: string): string {
	return text
		.normalize('NFD')
		.replace(/[\u0300-\u036f]/g, '')
		.toLowerCase();
}

/** Icon of each category, for its header and its filter chip. */
export const CATEGORY_ICON: Record<CategoryId, typeof LucideIcon> = {
	machines: Cpu,
	network: Network,
	virtualization: Boxes,
	storage: HardDrive,
	databases: Database,
	web: Globe,
	checks: HeartPulse,
	mail: Mail,
	observability: ChartLine,
	security: ShieldCheck,
	cloud: Cloud,
	apps: LayoutGrid,
	media: Tv
};

/** Translated title of a category. */
export function categoryTitle(id: CategoryId): string {
	switch (id) {
		case 'machines':
			return m.deviceform_cat_machines();
		case 'network':
			return m.deviceform_cat_network();
		case 'virtualization':
			return m.deviceform_cat_virtualization();
		case 'storage':
			return m.deviceform_cat_storage();
		case 'databases':
			return m.deviceform_cat_databases();
		case 'web':
			return m.deviceform_cat_web();
		case 'checks':
			return m.deviceform_cat_checks();
		case 'mail':
			return m.deviceform_cat_mail();
		case 'observability':
			return m.deviceform_cat_observability();
		case 'security':
			return m.deviceform_cat_security();
		case 'cloud':
			return m.deviceform_cat_cloud();
		case 'apps':
			return m.deviceform_cat_apps();
		case 'media':
			return m.deviceform_cat_media();
	}
}

function kindChoice(c: CollectorInfo): KindChoice {
	const category = categoryOf(c.kind);
	return {
		id: c.kind,
		kind: c.kind,
		feature: null,
		label: kindLabel(c.kind, c.label),
		summary: c.summary,
		icon: kindIcon(c.kind),
		category,
		beta: c.beta === true,
		noLogin: !needsLogin(c.credential_types),
		haystack: fold(
			[c.label, c.kind, c.summary, c.examples.join(' '), KIND_KEYWORDS[c.kind] ?? '', categoryTitle(category), c.beta ? 'beta' : ''].join(' ')
		)
	};
}

/**
 * Sorts the server's kinds into categories (see `categories.ts`), in a fixed
 * order so the picker reads the same on every instance. The agent is one
 * choice, with the relay and the Active Directory rollout beside it: what it
 * reports (Docker, disks, backups…) is found by search, then detected once it
 * runs. A kind this build does not know lands in "Other", untouched.
 */
export function groupCollectors(collectors: CollectorInfo[]): KindGroup[] {
	const agent = collectors.find((c) => c.kind === AGENT_KIND);
	const machines = categoryTitle('machines');
	const choices: KindChoice[] = collectors
		// A service an agent found is created by its agent, never from the form.
		.filter((c) => c.kind !== AGENT_SERVICE_KIND)
		// The demo kind exists for tests and demo data, never offered.
		.filter((c) => c.kind !== 'dummy')
		.map((c) =>
			c.kind === AGENT_KIND
				? {
						...kindChoice(c),
						haystack: fold(
							[c.label, c.kind, c.summary, KIND_KEYWORDS.agent, AGENT_FEATURES.map((f) => `${f.label} ${f.keywords}`).join(' '), machines].join(' ')
						)
					}
				: kindChoice(c)
		);
	if (agent) {
		// Relay and Active Directory deployment are not machines to watch: their own entries.
		for (const f of AGENT_FEATURES.filter((f) => f.id === 'relay' || f.id === 'ad')) {
			choices.push({
				id: `${AGENT_KIND}:${f.id}`,
				kind: AGENT_KIND,
				feature: f.id,
				label: f.label,
				summary: f.summary,
				icon: f.icon,
				category: 'machines',
				beta: false,
				noLogin: true,
				haystack: fold([f.label, f.summary, f.keywords, 'agent', machines].join(' '))
			});
		}
	}
	choices.sort((a, b) => rankInCategory(a.id) - rankInCategory(b.id) || a.label.localeCompare(b.label));
	return CATEGORY_IDS.map((id) => ({
		id,
		title: categoryTitle(id),
		icon: CATEGORY_ICON[id],
		choices: choices.filter((c) => c.category === id)
	})).filter((group) => group.choices.length > 0);
}

/** Whether a choice matches every word of `query` (an empty query matches everything). */
export function matchesQuery(choice: KindChoice, query: string): boolean {
	return fold(query)
		.split(/\s+/)
		.filter(Boolean)
		.every((w) => choice.haystack.includes(w));
}

/** The kind that enrols itself: no address form, an install command instead. */
export const AGENT_KIND = 'agent';
/** The only kind a network scan can find. */
export const SNMP_KIND = 'snmp';

/** Check intervals offered by the form. The server default is 60 s. */
export const INTERVALS = [
	{ value: 30, label: m.deviceform_interval_seconds({ value: 30 }) },
	{ value: 60, label: m.deviceform_interval_minutes({ value: 1 }) },
	{ value: 120, label: m.deviceform_interval_minutes({ value: 2 }) },
	{ value: 300, label: m.deviceform_interval_minutes({ value: 5 }) },
	{ value: 900, label: m.deviceform_interval_minutes({ value: 15 }) }
] as const;

export const DEFAULT_INTERVAL = 60;

/**
 * Suggests a display name from an address: the host without scheme, port or
 * path. `https://example.org/health` becomes `example.org`.
 */
export function suggestName(address: string): string {
	const trimmed = address.trim();
	if (!trimmed) return '';
	const withoutScheme = trimmed.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '');
	const host = withoutScheme.split(/[/?#]/)[0] ?? '';
	// IPv6 literals keep their brackets; anything else drops a trailing :port.
	if (host.startsWith('[')) return host.slice(0, host.indexOf(']') + 1);
	return host.replace(/:\d+$/, '') || trimmed;
}

/** A way in that is not a monitor kind: bringing monitors over from elsewhere (picker category "Import"). */
export interface ImportChoice {
	id: string;
	label: string;
	summary: string;
	icon: typeof LucideIcon;
	onrun: () => void;
}
