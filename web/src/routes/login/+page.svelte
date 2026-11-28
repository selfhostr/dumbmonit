<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * Sign in with a username and password, or through the identity provider
	 * when single sign-on is configured.
	 *
	 * This page only opens the session. Where the user goes next
	 * (`?redirect=`) is decided by the layout guard once the session is open,
	 * through `safeDestination`: one place navigates in the whole app. The SSO
	 * button is a plain link: the server sends the browser to the provider and
	 * back, then lands on `/` (or on `?error=oidc&reason=…` here).
	 */
	import { page } from '$app/state';
	import { ApiError } from '#lib/api/index.js';
	import { auth, safeDestination } from '#lib/stores/auth.svelte.js';
	import { Button, ClickSpark, DocLink, DotField, ErrorNotice, Field, shake } from '#lib/ui/index.js';
	import { KeyRound, FingerprintPattern, Info } from 'lucide-svelte';
	import { passkeysSupported } from '#lib/api/passkeys.js';
	import { tick } from 'svelte';
	import Logo from '#lib/components/Logo.svelte';
	import SwissCross from '#lib/components/SwissCross.svelte';
	import LanguageSelect from '#lib/components/LanguageSelect.svelte';
	import PasswordInput from '#lib/components/settings/PasswordInput.svelte';
	import Mascot from '#lib/components/Mascot.svelte';
	import ForgotPassword from '#lib/components/account/ForgotPassword.svelte';
	import { onMount } from 'svelte';

	// The last name that signed in on this browser, offered again next time.
	const LAST_USER_KEY = 'dumbmonit-last-username';
	let username = $state('');
	let password = $state('');
	onMount(() => {
		try {
			const last = localStorage.getItem(LAST_USER_KEY);
			if (last && !username) username = last;
		} catch {
			// Storage blocked: nothing to prefill.
		}
	});

	// Caps Lock is on while the password field has focus (read from the keyboard, so only once a key was pressed).
	let capsLock = $state(false);
	function trackCaps(event: KeyboardEvent) {
		if (typeof event.getModifierState === 'function') capsLock = event.getModifierState('CapsLock');
	}
	let passwordForm = $state<HTMLFormElement | null>(null);

	// Public demo: the account is shared and read-only, one click signs in.
	async function useDemoAccount() {
		username = 'demo';
		password = 'demo';
		await tick();
		passwordForm?.requestSubmit();
	}
	let sending = $state(false);
	// "Forgot password?" by email, when the instance can send the link.
	let forgotOpen = $state(false);
	// Second step: the server accepted the password and waits for a one-time
	// code. `pending` is the short-lived token that ties the two steps together.
	let pending = $state<string | null>(null);
	let code = $state('');
	let codeError = $state<string | null>(null);
	let usernameError = $state<string | null>(null);
	let failure = $state<{ title: string; error: unknown; compact?: boolean } | null>(null);
	let localError = $state<string | null>(null);

	// A refused sign-in shakes the gate once, and the pigeon's eyes cross
	// until the next attempt: the refusal is felt, the message says why.
	let gate = $state<HTMLElement | null>(null);
	$effect(() => {
		if (failure) shake(gate);
	});

	// The server answers 429 with the delay in its message; we count it down so
	// the button comes back on its own instead of leaving a dead form.
	let retryIn = $state(0);
	$effect(() => {
		if (retryIn <= 0) return;
		const timer = setTimeout(() => (retryIn -= 1), 1000);
		return () => clearTimeout(timer);
	});

	const destination = $derived(safeDestination(page.url.searchParams.get('redirect')));
	const cameFromElsewhere = $derived(destination !== '/');

	// The provider bounces back here with a short reason when SSO fails.
	const SSO_REASONS: Record<string, () => { title: string; detail: string }> = {
		not_configured: () => ({ title: m.auth_login_sso_not_configured_title(), detail: m.auth_login_sso_not_configured_detail() }),
		provider_unreachable: () => ({ title: m.auth_login_sso_provider_unreachable_title(), detail: m.auth_login_sso_provider_unreachable_detail() }),
		denied: () => ({ title: m.auth_login_sso_denied_title(), detail: m.auth_login_sso_denied_detail() }),
		state: () => ({ title: m.auth_login_sso_state_title(), detail: m.auth_login_sso_state_detail() }),
		exchange: () => ({ title: m.auth_login_sso_exchange_title(), detail: m.auth_login_sso_exchange_detail() }),
		invalid_token: () => ({ title: m.auth_login_sso_invalid_token_title(), detail: m.auth_login_sso_invalid_token_detail() }),
		no_account: () => ({ title: m.auth_login_sso_no_account_title(), detail: m.auth_login_sso_no_account_detail() }),
		disabled: () => ({ title: m.auth_login_sso_disabled_title(), detail: m.auth_login_sso_disabled_detail() }),
		internal: () => ({ title: m.auth_login_sso_internal_title(), detail: m.auth_login_sso_internal_detail() }),
		// SAML only.
		invalid_response: () => ({ title: m.auth_login_sso_invalid_response_title(), detail: m.auth_login_sso_invalid_response_detail() }),
		expired: () => ({ title: m.auth_login_sso_expired_title(), detail: m.auth_login_sso_expired_detail() }),
		replay: () => ({ title: m.auth_login_sso_replay_title(), detail: m.auth_login_sso_replay_detail() }),
		unsolicited: () => ({ title: m.auth_login_sso_unsolicited_title(), detail: m.auth_login_sso_unsolicited_detail() })
	};
	const ssoFailure = $derived.by(() => {
		const error = page.url.searchParams.get('error');
		if (error !== 'oidc' && error !== 'saml') return null;
		const reason = page.url.searchParams.get('reason') ?? 'internal';
		return (SSO_REASONS[reason] ?? SSO_REASONS.internal)();
	});

	const ssoHref = $derived(
		cameFromElsewhere ? `${auth.oidc.login_url}?redirect=${encodeURIComponent(destination)}` : auth.oidc.login_url
	);

	// Passkey: one gesture replaces password and second factor. Offered once the
	// instance has at least one, on a browser that can use it.
	let passkeyBusy = $state(false);
	const canUsePasskey = $derived(auth.passkeys && passkeysSupported());

	async function signInWithPasskey() {
		failure = null;
		localError = null;
		passkeyBusy = true;
		try {
			await auth.loginPasskey();
		} catch (cause) {
			failure = { title: m.auth_login_passkey_failed(), error: cause instanceof ApiError && cause.status !== 401 ? cause : new ApiError(m.auth_login_passkey_failed_detail(), 400) };
		} finally {
			passkeyBusy = false;
		}
	}

	function retryDelay(message: string): number | null {
		const match = /(\d+)\s*(s|sec|second)/i.exec(message);
		return match ? Number(match[1]) : null;
	}

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		failure = null;
		localError = null;
		usernameError = null;
		if (!username.trim()) usernameError = m.auth_login_username_required();
		if (!password) localError = m.auth_login_password_required();
		if (usernameError || localError) return;

		sending = true;
		try {
			pending = await auth.login(username.trim(), password);
			password = '';
			try {
				localStorage.setItem(LAST_USER_KEY, username.trim());
			} catch {
				// Not remembered: the field is just empty next time.
			}
			// Without a second factor, the layout guard notices the open session
			// and sends us to `destination`. Otherwise the code form takes over.
		} catch (cause) {
			if (cause instanceof ApiError && cause.status === 401) {
				failure = {
					title: m.auth_login_wrong_title(),
					error: new ApiError(m.auth_login_wrong_title(), 400),
					// Just the sentence: no hint, no repeated message.
					compact: true
				};
			} else if (cause instanceof ApiError && cause.status === 429) {
				const seconds = retryDelay(cause.message);
				retryIn = seconds ?? 30;
				failure = {
					title: m.auth_login_too_many(),
					error: new ApiError(
						seconds !== null ? m.auth_login_paused_seconds({ seconds }) : m.auth_login_paused(),
						429
					)
				};
			} else if (cause instanceof ApiError && cause.status === 409) {
				failure = {
					title: m.auth_login_no_account_title(),
					error: new ApiError(m.auth_login_no_account_detail(), 400)
				};
				// The status changed under us: the guard will move to /setup.
				await auth.refresh();
			} else {
				failure = { title: m.auth_login_failed(), error: cause };
			}
		} finally {
			sending = false;
		}
	}

	async function submitCode(event: SubmitEvent) {
		event.preventDefault();
		failure = null;
		codeError = null;
		if (!code.trim()) {
			codeError = m.auth_login_code_required();
			return;
		}
		if (pending === null) return;
		sending = true;
		try {
			await auth.loginTotp(pending, code.trim());
			code = '';
		} catch (cause) {
			if (cause instanceof ApiError && cause.status === 401) {
				if (/expired|start over|password again/i.test(cause.message)) {
					// The pending token is gone: back to the password step.
					pending = null;
					code = '';
					failure = { title: m.auth_login_start_again(), error: new ApiError(cause.message, 400) };
				} else {
					codeError = cause.message;
				}
			} else if (cause instanceof ApiError && cause.status === 429) {
				const seconds = retryDelay(cause.message);
				retryIn = seconds ?? 30;
				failure = { title: m.auth_login_too_many(), error: new ApiError(cause.message, 429) };
			} else {
				failure = { title: m.auth_login_failed(), error: cause };
			}
		} finally {
			sending = false;
		}
	}

	function backToPassword() {
		pending = null;
		code = '';
		codeError = null;
		failure = null;
	}
</script>

<svelte:head><title>{m.auth_login_page_title()}</title></svelte:head>

<div class="relative min-h-screen overflow-hidden bg-canvas">
	<DotField opacity={1} dotSpacing={13} />

	<div class="absolute top-3 inset-e-3 z-20 flex items-center gap-1 sm:top-4 sm:inset-e-4">
		<label for="login-language" class="sr-only">{m["settings.appearance.language_label"]()}</label>
		<LanguageSelect id="login-language" class="max-w-36 border-transparent bg-transparent" />
	</div>

	<main class="relative z-10 flex min-h-screen flex-col items-center justify-center px-4 py-12">
		<section bind:this={gate} class="gate-panel rise-in relative w-full max-w-sm rounded-[var(--radius-card)] border border-line p-6 shadow-float sm:p-7" aria-labelledby="gate-title">
			<!-- The pigeon peeks over the corner: the only playful note on an otherwise plain gate. -->
			<Mascot mood={failure ? 'dizzy' : 'watch'} class="mascot pointer-events-none absolute -top-12 -inset-e-4 size-20 rotate-6 sm:-top-16 sm:-inset-e-6 sm:size-28" />
			<div class="flex items-center gap-2.5">
				<Logo class="size-8" />
				<div class="min-w-0">
					<p class="m-0 flex items-center gap-1.5 text-[1.05rem] leading-tight font-bold tracking-tight text-ink">
						DumbMonit<SwissCross class="size-3.5" />
					</p>
					<p class="m-0 text-xs text-ink-2">{m.brand_tagline()}</p>
				</div>
			</div>

			{#if pending !== null}
				<h1 id="gate-title" class="display mt-6 text-[1.75rem] text-ink sm:text-3xl">{m.auth_login_step_title()}</h1>
				<p class="mt-2 text-sm text-ink-2">
					{m.auth_login_step_intro()}
				</p>

				<form class="mt-6 grid gap-4" onsubmit={submitCode} novalidate>
					<Field label={m.auth_login_code_label()} for="totp-code" error={codeError}>
						<!-- svelte-ignore a11y_autofocus -->
						<input
							id="totp-code"
							type="text"
							class="input tnum tracking-[0.2em]"
							bind:value={code}
							autocomplete="one-time-code"
							inputmode="text"
							autocapitalize="off"
							spellcheck="false"
							autofocus
							disabled={sending}
							aria-invalid={codeError ? 'true' : undefined}
							oninput={() => (codeError = null)}
						/>
					</Field>

					{#if failure}
						<ErrorNotice title={failure.title} error={failure.error} />
					{/if}

					<ClickSpark class="w-full">
						<Button type="submit" variant="primary" size="lg" class="w-full" loading={sending} disabled={retryIn > 0}>
							{#if retryIn > 0}
								<span class="tnum">{m.auth_login_retry_in({ seconds: retryIn })}</span>
							{:else}
								{m.auth_login_verify()}
							{/if}
						</Button>
					</ClickSpark>
					<Button type="button" variant="ghost" size="sm" class="justify-self-start" onclick={backToPassword}>
						{m.auth_login_back()}
					</Button>
				</form>
			{:else if forgotOpen}
				<ForgotPassword initial={username} onback={() => (forgotOpen = false)} />
			{:else}
			<h1 id="gate-title" class="display mt-6 text-[1.75rem] text-ink sm:text-3xl">{m.auth_login_title()}</h1>
			<p class="mt-2 text-sm text-ink-2">
				{#if cameFromElsewhere}
					{m.auth_login_intro_return()}
				{:else}
					{m.auth_login_intro()}
				{/if}
			</p>

			{#if ssoFailure}
				<div class="mt-5">
					<ErrorNotice title={ssoFailure.title} error={new ApiError(ssoFailure.detail, 400)} />
				</div>
			{/if}

			{#if auth.oidc.enabled}
				<div class="mt-6">
					<!-- A full navigation, not a SvelteKit route: the server redirects to the provider. -->
					<Button href={ssoHref} variant="secondary" size="lg" class="w-full" data-sveltekit-reload>
						<KeyRound class="size-4" aria-hidden="true" />
						{m.auth_login_sso_button({ provider: auth.oidc.provider_name })}
					</Button>
				</div>
			{/if}

			{#if auth.saml.enabled}
				<div class={auth.oidc.enabled ? 'mt-3' : 'mt-6'}>
					<Button href="/api/auth/saml/start" variant="secondary" size="lg" class="w-full" data-sveltekit-reload>
						<KeyRound class="size-4" aria-hidden="true" />
						{m.auth_login_sso_button({ provider: auth.saml.label })}
					</Button>
				</div>
			{/if}

			{#if auth.oidc.enabled || auth.saml.enabled}
				<div class="mt-5 flex items-center gap-3 text-[0.75rem] font-semibold tracking-wide text-ink-3 uppercase" aria-hidden="true">
					<span class="h-px flex-1 bg-line"></span>
					{m.auth_login_or()}
					<span class="h-px flex-1 bg-line"></span>
				</div>
			{/if}

			{#if auth.demo}
				<div class="mt-5 rounded-lg border border-advisory/40 bg-advisory-soft px-4 py-3 text-sm text-ink">
					<p class="flex items-center gap-2 font-semibold">
						<Info class="size-4 shrink-0 text-advisory-ink" aria-hidden="true" />
						{m.auth_login_demo_hint()}
					</p>
					<p class="mt-1 text-ink-2">{m.auth_login_demo_readonly()}</p>
					<Button variant="secondary" size="sm" class="mt-3" onclick={() => void useDemoAccount()}>{m.auth_login_demo_button()}</Button>
				</div>
			{/if}

			{#if canUsePasskey}
				<div class="mt-6">
					<Button variant="secondary" size="lg" class="w-full" loading={passkeyBusy} onclick={() => void signInWithPasskey()}>
						<FingerprintPattern class="size-4" aria-hidden="true" />
						{m.auth_login_passkey_button()}
					</Button>
				</div>
				<div class="mt-5 flex items-center gap-3 text-[0.75rem] font-semibold tracking-wide text-ink-3 uppercase" aria-hidden="true">
					<span class="h-px flex-1 bg-line"></span>
					{m.auth_login_or()}
					<span class="h-px flex-1 bg-line"></span>
				</div>
			{/if}

			<form bind:this={passwordForm} class={`grid gap-4 ${auth.oidc.enabled || auth.saml.enabled || canUsePasskey ? 'mt-5' : 'mt-6'}`} onsubmit={submit} novalidate>
				<Field label={m.auth_login_username()} for="username" error={usernameError} help={auth.ldap.enabled ? m.auth_login_username_ldap_help() : undefined}>
					<!-- svelte-ignore a11y_autofocus -->
					<input
						id="username"
						type="text"
						class="input"
						bind:value={username}
						autocomplete="username"
						autocapitalize="off"
						spellcheck="false"
						autofocus
						disabled={sending}
						aria-invalid={usernameError ? 'true' : undefined}
						oninput={() => (usernameError = null)}
					/>
				</Field>

				<Field label={m.auth_login_password()} for="password" error={localError}>
					<!-- Key events bubble up from the input; the wrapper is no control. -->
					<div role="presentation" onkeydown={trackCaps} onkeyup={trackCaps} onfocusout={() => (capsLock = false)}>
						<PasswordInput
							id="password"
							bind:value={password}
							autocomplete="current-password"
							disabled={sending}
							invalid={localError !== null}
							oninput={() => (localError = null)}
						/>
					</div>
					<p role="status" class="text-[0.8125rem] text-warning-ink empty:hidden">{#if capsLock}{m.w2global_login_caps_lock()}{/if}</p>
					{#if auth.passwordReset}
						<button
							type="button"
							class="accent-link inline-flex min-h-10 items-center justify-self-start text-[0.8125rem] font-medium text-ink-2 transition-colors hover:text-signal-ink hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-signal"
							onclick={() => {
								failure = null;
								forgotOpen = true;
							}}
						>
							{m.w2global_login_forgot()}
						</button>
					{:else}
						<DocLink page="faq/#i-lost-the-password" label={m.w2global_login_forgot()} />
					{/if}
				</Field>

				{#if failure}
					<ErrorNotice title={failure.title} error={failure.error} compact={failure.compact} />
				{/if}

				<ClickSpark class="w-full">
					<Button type="submit" variant="primary" size="lg" class="w-full" loading={sending} disabled={retryIn > 0}>
						{#if retryIn > 0}
							<span class="tnum">{m.auth_login_retry_in({ seconds: retryIn })}</span>
						{:else}
							{m.auth_login_submit()}
						{/if}
					</Button>
				</ClickSpark>
			</form>
			{/if}
		</section>

		<p class="mt-6 text-[0.8125rem] text-ink-2">{m.auth_login_footer()}</p>
	</main>
</div>

<style>
	/* The mascot casts the same soft shadow as the panel, as if it sat on it. */
	:global(.mascot) {
		filter: drop-shadow(0 10px 18px rgb(0 0 0 / 0.18));
	}

	/* The faceplate surface, slightly translucent so the dot field shows through. */
	.gate-panel {
		background:
			linear-gradient(180deg, rgb(255 255 255 / 0.04), rgb(0 0 0 / 0.02)),
			repeating-linear-gradient(180deg, transparent 0 3px, rgb(127 127 127 / 0.025) 3px 4px),
			color-mix(in srgb, var(--c-surface) 95%, transparent);
		backdrop-filter: blur(10px);
		-webkit-backdrop-filter: blur(10px);
	}
</style>
