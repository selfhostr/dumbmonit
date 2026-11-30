<script lang="ts">
	/**
	 * Confirmation of a sensitive action: backup export or restore, write API
	 * token, new administrator, sign-in settings, unsigned agent builds. The
	 * server refuses with 403 `reauth_required` when the session's last sign-in
	 * is more than a few minutes old; the API client opens this dialog, then
	 * replays the request with what was typed. Mounted once by the root layout.
	 */
	import { onMount } from 'svelte';
	import { LogOut, ShieldCheck } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { setReauthHandler } from '#lib/api/index.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { Button, Field } from '#lib/ui/index.js';
	import PasswordInput from '#lib/components/settings/PasswordInput.svelte';

	let dialog = $state<HTMLDialogElement | null>(null);
	let secret = $state('');
	let wrong = $state(false);
	let pending: ((value: string | null) => void) | null = null;

	/** What this account confirms with: its password, an authenticator code, or a new sign-in. */
	const mode = $derived(auth.user?.auth === 'password' ? 'password' : auth.user?.totp_enabled ? 'code' : 'signin');

	function settle(value: string | null) {
		const resolve = pending;
		pending = null;
		secret = '';
		dialog?.close();
		resolve?.(value);
	}

	onMount(() => {
		setReauthHandler((_message, retry) => {
			// Another request is already waiting for an answer: this one gives up
			// rather than stacking dialogs.
			if (pending) return Promise.resolve(null);
			wrong = retry;
			secret = '';
			dialog?.showModal();
			return new Promise<string | null>((resolve) => (pending = resolve));
		});
		return () => {
			setReauthHandler(null);
			settle(null);
		};
	});

	function submit(event: SubmitEvent) {
		event.preventDefault();
		if (secret) settle(secret);
	}

	async function signInAgain() {
		settle(null);
		// The layout guard sends the user to the sign-in screen.
		await auth.logout();
	}
</script>

<dialog
	bind:this={dialog}
	class="m-auto w-[min(92vw,28rem)] rounded-[var(--radius-card)] border border-line bg-surface p-0 text-ink shadow-float backdrop:bg-black/60"
	aria-labelledby="reauth-title"
	oncancel={(event) => {
		event.preventDefault();
		settle(null);
	}}
>
	<form class="grid gap-4 p-5" onsubmit={submit} novalidate>
		<div class="flex items-center gap-2">
			<ShieldCheck class="size-5 text-ink-2" aria-hidden="true" />
			<h2 id="reauth-title" class="m-0 text-base font-bold">{m.app_reauth_title()}</h2>
		</div>
		<p class="m-0 text-sm text-ink-2">
			{mode === 'password' ? m.app_reauth_password_lead() : mode === 'code' ? m.app_reauth_code_lead() : m.app_reauth_signin_lead()}
		</p>
		{#if mode === 'password'}
			<Field label={m.app_reauth_password()} for="reauth-secret" error={wrong ? m.app_reauth_wrong_password() : null}>
				<PasswordInput id="reauth-secret" bind:value={secret} autocomplete="current-password" autofocus invalid={wrong} oninput={() => (wrong = false)} />
			</Field>
		{:else if mode === 'code'}
			<Field label={m.app_reauth_code()} for="reauth-secret" error={wrong ? m.app_reauth_wrong_code() : null}>
				<input
					id="reauth-secret"
					class="input tnum min-h-10"
					inputmode="numeric"
					autocomplete="one-time-code"
					aria-invalid={wrong}
					bind:value={secret}
					oninput={() => (wrong = false)}
				/>
			</Field>
		{/if}
		<div class="flex flex-wrap justify-end gap-2">
			<Button variant="ghost" onclick={() => settle(null)}>{m.app_reauth_cancel()}</Button>
			{#if mode === 'signin'}
				<Button variant="primary" onclick={() => void signInAgain()}>
					<LogOut class="size-4" aria-hidden="true" />{m.app_reauth_sign_in_again()}
				</Button>
			{:else}
				<Button type="submit" variant="primary" disabled={!secret}>{m.app_reauth_confirm()}</Button>
			{/if}
		</div>
	</form>
</dialog>
