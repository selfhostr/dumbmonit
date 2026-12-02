/**
 * The home page (`GET /api/dashboards/home`): the Overview, or a dashboard in
 * its place, chosen by the account or set for the instance by an
 * administrator. Read by the home route and the Dashboards page; kept between
 * them so `/` does not flash the Overview before the dashboard when you come
 * back to it. Read again for another account.
 */
import { getDashboardHome, setDashboardHome, setInstanceHome, type DashboardHome, type HomeChoice } from '#lib/api/dashboards.js';
import { auth } from '#lib/stores/auth.svelte.js';

class HomeStore {
	/** `null` until read. */
	data = $state<DashboardHome | null>(null);
	/** The last read failed: `/` shows the Overview. */
	failed = $state(false);
	#owner: string | null = null;

	/** Whether the answer in hand belongs to the signed-in account. */
	get ready(): boolean {
		return (this.data !== null || this.failed) && this.#owner === (auth.user?.username ?? null);
	}

	/** The dashboard `/` shows, `null` for the Overview (also while unknown). */
	get dashboard() {
		return this.ready ? (this.data?.dashboard ?? null) : null;
	}

	async load(signal?: AbortSignal): Promise<void> {
		const owner = auth.user?.username ?? null;
		if (owner !== this.#owner) {
			this.data = null;
			this.failed = false;
		}
		try {
			const data = await getDashboardHome(signal);
			if (signal?.aborted) return;
			this.#owner = owner;
			this.data = data;
			this.failed = false;
		} catch (cause) {
			if (signal?.aborted || (cause instanceof DOMException && cause.name === 'AbortError')) return;
			this.#owner = owner;
			this.failed = true;
		}
	}

	async choose(choice: HomeChoice, dashboardId: number | null = null): Promise<void> {
		this.data = await setDashboardHome(choice, dashboardId);
		this.#owner = auth.user?.username ?? null;
		this.failed = false;
	}

	async setInstance(dashboardId: number | null): Promise<void> {
		this.data = await setInstanceHome(dashboardId);
		this.#owner = auth.user?.username ?? null;
		this.failed = false;
	}
}

export const homeStore = new HomeStore();
