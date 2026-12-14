<script lang="ts">
	/**
	 * Settings → My account → Mobile app: connect the DumbMonit app on a phone.
	 *
	 * One button asks the server for a one-time code (two minutes, this account
	 * only) and shows the `dumbmonit://pair` link as a QR code to scan with the
	 * app, or to copy and paste into it. The link also carries the address of
	 * this server (`DUMBMONIT_PUBLIC_LISTEN_URL` when set, otherwise the one the
	 * browser shows, with a hint) and, with a self-signed certificate, the pin of its key, so
	 * the app trusts that certificate and no other. The phone then holds its own
	 * device key for this account, renewed while it is used, listed under
	 * "Signed-in devices" and signed out from there.
	 */
	import qrcode from 'qrcode-generator';
	import { QrCode, RefreshCw } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import type { MobilePairing } from '#lib/api/index.js';
	import { createMobilePairing } from '#lib/api/mobile.js';
	import { BASE } from '#lib/paths.js';
	import { clock, pairingBaseUrl, secondsLeft } from '#lib/mobile-app.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { Button, CopyBlock, ErrorNotice, Panel } from '#lib/ui/index.js';

	let pairing = $state<MobilePairing | null>(null);
	/** When the shown code was received (ms), for the countdown. */
	let issuedAt = $state(0);
	let now = $state(0);
	let busy = $state(false);
	let failure = $state<unknown>(null);

	const left = $derived(pairing ? secondsLeft(issuedAt, pairing.expires_in, now) : 0);
	const expired = $derived(pairing !== null && left === 0);
	const qrSvg = $derived.by(() => {
		if (!pairing || expired) return '';
		const qr = qrcode(0, 'M');
		qr.addData(pairing.link);
		qr.make();
		return qr.createSvgTag({ cellSize: 4, margin: 2, scalable: true });
	});

	// The countdown: one tick a second while a code is shown, none after.
	$effect(() => {
		const current = pairing;
		if (!current) return;
		const timer = setInterval(() => {
			now = Date.now();
			if (secondsLeft(issuedAt, current.expires_in, now) === 0) clearInterval(timer);
		}, 1000);
		return () => clearInterval(timer);
	});

	async function generate() {
		busy = true;
		failure = null;
		try {
			const created = await createMobilePairing(pairingBaseUrl(window.location.origin, BASE));
			issuedAt = Date.now();
			now = issuedAt;
			pairing = created;
		} catch (cause) {
			failure = cause;
		} finally {
			busy = false;
		}
	}
</script>

{#if auth.available && auth.configured && auth.authenticated}
	<Panel id="mobile-app" title={m.mobile_app_section_title()} description={m.mobile_app_section_description()}>
		<ol class="grid list-decimal gap-1 ps-5 text-[0.8125rem] text-ink-2">
			<li>{m.mobile_app_step_install()}</li>
			<li>{m.mobile_app_step_scan()}</li>
			<li>{m.mobile_app_step_done()}</li>
		</ol>

		{#if pairing && !expired}
			<div class="mt-4 grid gap-4 md:grid-cols-[auto_1fr] md:items-start" data-testid="mobile-pairing">
				<div class="qr w-fit rounded-lg border border-line bg-white p-2" role="img" aria-label={m.mobile_app_qr_label()}>
					<!-- eslint-disable-next-line svelte/no-at-html-tags -- SVG built locally from the pairing link, never from user content. -->
					{@html qrSvg}
				</div>
				<div class="grid min-w-0 gap-3">
					<p class="tnum text-sm font-semibold text-ink" role="timer">{m.mobile_app_expires_in({ time: clock(left) })}</p>
					<p class="break-all text-[0.8125rem] text-ink" data-testid="mobile-address">
						{m.mobile_app_address({ address: pairing.address })}
					</p>
					{#if !pairing.configured}
						<p class="text-[0.75rem] text-ink-2">{m.mobile_app_address_hint()}</p>
					{/if}
					<CopyBlock value={pairing.link} label={m.mobile_app_copy_link()} />
					<p class="text-[0.75rem] text-ink-2">{m.mobile_app_link_hint()}</p>
					<div>
						<Button size="sm" variant="ghost" loading={busy} disabled={busy} onclick={() => void generate()}>
							<RefreshCw class="size-4" aria-hidden="true" />
							{m.mobile_app_new_code()}
						</Button>
					</div>
				</div>
			</div>
		{:else}
			{#if expired}
				<p class="mt-4 text-sm text-ink-2" role="status">{m.mobile_app_expired()}</p>
			{/if}
			<div class="mt-4">
				<Button size="sm" variant="secondary" loading={busy} disabled={busy} onclick={() => void generate()}>
					<QrCode class="size-4" aria-hidden="true" />
					{expired ? m.mobile_app_new_code() : m.mobile_app_generate()}
				</Button>
			</div>
		{/if}

		{#if failure}
			<div class="mt-3"><ErrorNotice error={failure} title={m.mobile_app_generate_error()} /></div>
		{/if}
	</Panel>
{/if}

<style>
	.qr :global(svg) {
		display: block;
		width: 12rem;
		height: 12rem;
		max-width: 100%;
	}
</style>
