import type { GrantLevel, Role } from './auth.js';

// --- Teams ---------------------------------------------------------------------

/** Where a team member comes from: added by hand or by an IdP group. */
export type MemberSource = 'manual' | 'idp';

export interface TeamMember {
	user_id: number;
	username: string;
	display_name: string;
	role: Role;
	source: MemberSource;
}

/**
 * A right on a folder of devices. `folder` is `"*"` (every device), `""` (devices
 * without a folder) or a folder name (sub-folders `Paris/…` included).
 */
export interface TeamGrant {
	folder: string;
	level: GrantLevel;
}

export interface Team {
	id: number;
	name: string;
	description: string;
	idp_groups: string[];
	members: TeamMember[];
	grants: TeamGrant[];
	created_at: string;
}

/** Absent fields stay unchanged on `PUT`. `members` lists the manual members only. */
export interface TeamInput {
	name?: string;
	description?: string;
	idp_groups?: string[];
	members?: number[];
	grants?: TeamGrant[];
}

export type UnassignedAccess = 'all' | 'none';

export interface TeamsResponse {
	teams: Team[];
	folders: string[];
	settings: { unassigned_access: UnassignedAccess };
}
