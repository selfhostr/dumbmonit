/** Teams (per-folder rights). Admin routes. */
import { request } from './client';
import type {
	Team,
	TeamInput,
	TeamsResponse,
	UnassignedAccess
} from './types';

export function listTeams(signal?: AbortSignal): Promise<TeamsResponse> {
	return request<TeamsResponse>('/teams', { signal });
}

export function createTeam(payload: TeamInput): Promise<Team> {
	return request<Team>('/teams', { method: 'POST', body: payload });
}

export function updateTeam(id: number, payload: TeamInput): Promise<Team> {
	return request<Team>(`/teams/${id}`, { method: 'PUT', body: payload });
}

export function deleteTeam(id: number): Promise<void> {
	return request<void>(`/teams/${id}`, { method: 'DELETE' });
}

export function saveTeamsSettings(unassigned_access: UnassignedAccess): Promise<{ unassigned_access: UnassignedAccess }> {
	return request<{ unassigned_access: UnassignedAccess }>('/teams/settings', { method: 'PUT', body: { unassigned_access } });
}
