<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * The wall's living backdrop: a Paris rooftop, the Eiffel Tower, and the
	 * DumbMonit pigeons going about their day.
	 *
	 * Drawn on a 1920 × 1080 stage scaled to cover its box (bottom-anchored;
	 * `focus` picks which part stays in view on a narrow screen). The sky
	 * follows the real hour — dawn, day, golden hour, dusk, night, with the sun
	 * or the moon on its arc, lit windows, the tower's golden lights and its
	 * sparkle for the first five minutes of every hour after dark — inside the
	 * brightness band of the wall's theme (see `daylight.ts`).
	 *
	 * The network's state is woven in: clouds gather with advisories, a storm
	 * brings a soft drizzle and a slightly darker sky, the pigeon in the beret
	 * stops strolling and turns to the list, the croissant pigeon opens an
	 * umbrella, the napper wakes up. A new problem startles everyone once.
	 *
	 * Motion is constant and gentle: drifting clouds, chimney smoke, a stroll,
	 * Mimi nibbling her croissant (crumbs fly at each peck), blinks, a snore.
	 * Every 40–80 s one small moment plays (a fly-by with a loop-the-loop, a
	 * baguette delivery that drops a crumb on the croissant, a red balloon, a
	 * hat tip, the napper waking for a look around, the tower sparkling at
	 * night). All of it is transform and opacity on small layers; nothing
	 * flashes. Hidden tabs pause everything; reduced motion freezes the scene
	 * in a still pose.
	 *
	 * The board covers the left of the stage and the clock the top right: the
	 * landmarks, the cast and every flight keep to the middle and the lower
	 * right (see `geometry.ts`). The wall only ever paints it dark.
	 */
	import { tick, untrack } from 'svelte';
	import { reducedMotion } from '#lib/ui/index.js';
	import WallPigeon from './WallPigeon.svelte';
	import {
		STAGE_W,
		STAGE_H,
		LEDGE_Y,
		FAR_BACK,
		FAR_FRONT,
		BUTTE,
		SACRE_COEUR,
		SACRE_COEUR_SHADE,
		ARC,
		ARC_RELIEFS,
		OPERA,
		TOWER,
		TOWER_LATTICE,
		TOWER_SPARKS,
		TOWER_TOP,
		HAUSSMANN,
		SMOKE_AT,
		CROISSANT,
		CROISSANT_AT,
		PLANTER,
		LAMP_POST,
		ZINC_SEAMS,
		STARS,
		RAIN,
		litWindows
	} from './geometry';
	import {
		phaseAt,
		isLit,
		celestialAt,
		isSparkleTime,
		sceneStyle,
		type SceneMood,
		type SceneTheme
	} from './daylight';

	interface Props {
		theme: SceneTheme;
		now: Date;
		mood?: SceneMood | 'ok' | 'warn' | 'critical';
		/** Problems on the board: the number on the protest sign. */
		problems: number;
		/** Bumped by the wall when a new problem appears: everyone startles once. */
		startle?: number;
		/** The tab is hidden: nothing moves, nothing is scheduled. */
		paused?: boolean;
		/** Stage x kept in view when the box is narrower than the stage (0: left edge). */
		focus?: number;
		/** A short landmark gesture, replayed whenever `at` changes. */
		pulse?: { kind: 'down' | 'up' | 'resolved'; at: number } | null;
		class?: string;
	}

	let {
		theme,
		now,
		mood: moodIn = 'calm',
		problems,
		startle = 0,
		paused = false,
		focus = 0,
		pulse = null,
		class: className = ''
	}: Props = $props();

	// The wall's vocabulary (ok / warn / critical) maps onto the scene's own.
	const mood = $derived<SceneMood>(
		moodIn === 'storm' || moodIn === 'critical'
			? 'storm'
			: moodIn === 'clouded' || moodIn === 'warn'
				? 'clouded'
				: 'calm'
	);

	// --- The gesture ---------------------------------------------------------------

	let active = $state<'down' | 'up' | 'resolved' | null>(null);
	let playKey = $state(0);
	let seen: number | null = untrack(() => pulse?.at ?? null);
	let pulseTimer: ReturnType<typeof setTimeout> | undefined;
	$effect(() => {
		const p = pulse;
		if (!p || p.at === seen) return;
		seen = p.at;
		active = null;
		clearTimeout(pulseTimer);
		void tick().then(() => {
			active = p.kind;
			playKey++;
			pulseTimer = setTimeout(() => (active = null), p.kind === 'resolved' ? 7000 : 5200);
		});
	});
	$effect(() => () => clearTimeout(pulseTimer));

	const motion = !reducedMotion();

	// --- Stage fit ----------------------------------------------------------------

	let boxW = $state(0);
	let boxH = $state(0);
	const scale = $derived(boxW && boxH ? Math.max(boxW / STAGE_W, boxH / STAGE_H) : 0);
	const offsetX = $derived(
		Math.min(0, Math.max(boxW - STAGE_W * scale, boxW / 2 - focus * scale))
	);
	const offsetY = $derived(boxH - STAGE_H * scale);

	// --- Light --------------------------------------------------------------------

	// Re-read once a minute: nothing in the sky moves faster than that.
	const minuteKey = $derived(Math.floor(now.getTime() / 60_000));
	const minute = $derived(new Date(minuteKey * 60_000));
	const phase = $derived(phaseAt(minute));
	const lit = $derived(isLit(phase));
	const body = $derived(celestialAt(minute));
	const style = $derived(sceneStyle(theme, phase, mood));
	const starsOn = $derived(phase === 'night' || phase === 'dusk' || (theme !== 'light' && phase === 'dawn'));

	// Windows light up in a different pattern every couple of minutes.
	let windowSeed = $state(1);
	const litSet = $derived(lit ? litWindows(windowSeed, HAUSSMANN.windows.length, phase === 'night' ? 0.18 : 0.3) : new Set<number>());

	const trouble = $derived(problems > 0);
	const raining = $derived(mood === 'storm');
	const cloudCount = $derived(mood === 'storm' ? 7 : mood === 'clouded' ? 5 : 3);
	const CLOUDS = [
		{ y: 120, s: 1.1, dur: 260, delay: -40 },
		{ y: 300, s: 0.8, dur: 320, delay: -210 },
		{ y: 470, s: 0.6, dur: 360, delay: -120 },
		{ y: 200, s: 0.95, dur: 290, delay: -150 },
		{ y: 400, s: 1.25, dur: 340, delay: -290 },
		{ y: 60, s: 0.7, dur: 300, delay: -250 },
		{ y: 540, s: 1.0, dur: 380, delay: -60 }
	];

	// --- The cast -------------------------------------------------------------------

	/** Gaston, in the beret, strolls along the parapet between these points. */
	const STROLL = [890, 1210];
	const SIGN_SPOT = 900;
	let gastonX = $state(1040);
	let gastonWalkMs = $state(0);
	let gastonWalking = $state(false);
	let gastonLook = $state(0);
	let gastonPeck = $state(false);
	let gastonTip = $state(false);

	/** Mimi nibbles the croissant at her feet. */
	let mimiLookY = $state(0);
	let mimiLookX = $state(0.5);
	const mimiNibbling = $derived(!trouble && mimiLookY === 0);

	/** Jules naps on the lamp post. */
	let julesAwake = $state(false);
	let julesLook = $state(0);

	let startled = $state(false);
	let sparkleMoment = $state(false);
	const sparkling = $derived(lit && (sparkleMoment || isSparkleTime(minute)));

	/** One-off props for the moments. */
	let flyer = $state<null | { baguette: boolean }>(null);
	let balloonOn = $state(false);
	let crumbOn = $state(false);
	let feathers = $state<{ id: number; x: number; drift: number; delay: number }[]>([]);
	let flyerEl = $state<HTMLDivElement | null>(null);
	let balloonEl = $state<HTMLDivElement | null>(null);
	let crumbEl = $state<HTMLDivElement | null>(null);

	// --- Scheduling ------------------------------------------------------------------

	// Every timer carries the epoch it was set under; a pause, a change of
	// mood or a teardown bumps it and every stale callback does nothing.
	let epoch = 0;
	const running: Animation[] = [];
	function later(fn: () => void, ms: number) {
		const mine = epoch;
		setTimeout(() => {
			if (mine === epoch) fn();
		}, ms);
	}
	const between = (a: number, b: number) => a + Math.random() * (b - a);

	function stopAll() {
		epoch++;
		for (const animation of running.splice(0)) animation.cancel();
		flyer = null;
		balloonOn = false;
		crumbOn = false;
		gastonTip = false;
		gastonPeck = false;
		sparkleMoment = false;
		julesAwake = trouble;
		mimiLookY = 0;
	}

	function stroll() {
		if (trouble) return;
		const target = Math.round(between(STROLL[0], STROLL[1]));
		const distance = Math.abs(target - gastonX);
		if (distance < 60) {
			later(stroll, 1500);
			return;
		}
		gastonLook = target > gastonX ? 0.7 : -0.7;
		gastonWalkMs = Math.round((distance / 34) * 1000);
		gastonWalking = true;
		gastonX = target;
		later(() => {
			gastonWalking = false;
			gastonLook = 0;
			// Now and then a peck at something on the stone.
			if (Math.random() < 0.5) {
				later(() => (gastonPeck = true), 1200);
				later(() => (gastonPeck = false), 2600);
			}
			later(stroll, between(5000, 11000));
		}, gastonWalkMs);
	}

	function toSignSpot() {
		const distance = Math.abs(SIGN_SPOT - gastonX);
		gastonLook = -0.8;
		gastonWalkMs = Math.round((distance / 60) * 1000);
		gastonWalking = distance > 4;
		gastonX = SIGN_SPOT;
		later(() => (gastonWalking = false), gastonWalkMs);
	}

	function animate(el: HTMLElement | null, frames: Keyframe[], options: KeyframeAnimationOptions): Promise<void> {
		if (!el || !('animate' in el)) return Promise.resolve();
		const animation = el.animate(frames, options);
		running.push(animation);
		return animation.finished.then(
			() => undefined,
			() => undefined
		);
	}

	/**
	 * The fly-by, in stage units: in from the right under the clock, a
	 * loop-the-loop in the free sky between the board's columns (left of the
	 * tower), then away over the top. `y` is the height of the way in.
	 */
	const LOOP_X = 1020;
	const LOOP_R = 125;
	/** Share of the flight spent coming in: the crumb drops over Mimi at a fifth of it. */
	const FLIGHT_IN = 0.4;
	function flightFrames(y: number): Keyframe[] {
		const frame = (x: number, top: number, deg: number, offset: number): Keyframe => ({
			transform: `translate(${Math.round(x)}px, ${Math.round(top)}px) rotate(${Math.round(deg)}deg)`,
			offset
		});
		const frames = [frame(2160, y, -4, 0), frame(1600, y - 6, 2, FLIGHT_IN / 2), frame(LOOP_X, y - 10, 0, FLIGHT_IN)];
		// Once round the circle, from its bottom, left then up: the pigeon turns with it.
		const cy = y - 10 - LOOP_R;
		for (let i = 1; i <= 12; i++) {
			const t = i / 12;
			const a = Math.PI / 2 + t * Math.PI * 2;
			frames.push(frame(LOOP_X + LOOP_R * Math.cos(a), cy + LOOP_R * Math.sin(a), 360 * t, FLIGHT_IN + t * 0.34));
		}
		frames.push(frame(LOOP_X - 150, y - 70, 354, 0.84), frame(LOOP_X - 190, -320, 350, 1));
		return frames;
	}

	type Moment = 'flyby' | 'baguette' | 'balloon' | 'beret' | 'wake' | 'sparkle';
	let deck: Moment[] = [];
	function nextMoment(): Moment | null {
		const allowed: Moment[] = ['flyby', 'baguette', 'balloon', 'wake'];
		if (!trouble) allowed.push('beret');
		if (lit) allowed.push('sparkle');
		deck = deck.filter((m) => allowed.includes(m));
		if (deck.length === 0) deck = [...allowed].sort(() => Math.random() - 0.5);
		return deck.shift() ?? null;
	}

	async function play(moment: Moment) {
		const mine = epoch;
		if (moment === 'flyby' || moment === 'baguette') {
			flyer = { baguette: moment === 'baguette' };
			await tick();
			// Below the clock on the way in (the pigeon's body sits ~80 units under `y`).
			const y = between(300, 350);
			const duration = 19000;
			if (moment === 'baguette') {
				// The crumb leaves the baguette right above Mimi, who looks up, then eats it.
				const drop = duration * (FLIGHT_IN / 2);
				later(() => {
					crumbOn = true;
					mimiLookY = -1;
					void tick().then(() =>
						animate(crumbEl, [
							{ transform: `translate(1660px, ${y + 114}px) rotate(0deg)` },
							{ transform: `translate(${CROISSANT_AT.x - 30}px, ${CROISSANT_AT.y - 40}px) rotate(220deg)` }
						], { duration: 2600, easing: 'cubic-bezier(0.45, 0, 0.85, 0.6)', fill: 'forwards' })
					);
				}, drop);
				later(() => (mimiLookY = 0.7), drop + 2600);
				later(() => {
					crumbOn = false;
					mimiLookY = 0;
				}, drop + 5200);
			}
			await animate(flyerEl, flightFrames(y), { duration, easing: 'linear', fill: 'forwards' });
			if (mine === epoch) flyer = null;
		} else if (moment === 'balloon') {
			balloonOn = true;
			await tick();
			await animate(
				balloonEl,
				[
					{ transform: 'translate(1420px, 980px)' },
					{ transform: 'translate(1360px, 520px)', offset: 0.45 },
					{ transform: 'translate(1290px, -260px)' }
				],
				{ duration: 52000, easing: 'cubic-bezier(0.3, 0, 0.6, 1)', fill: 'forwards' }
			);
			if (mine === epoch) balloonOn = false;
		} else if (moment === 'beret') {
			// Stop, face the room, lift the beret — and put it back.
			later(() => {
				gastonLook = 0;
				gastonTip = true;
			}, 200);
			later(() => (gastonTip = false), 2600);
		} else if (moment === 'wake') {
			julesAwake = true;
			julesLook = -0.8;
			later(() => (julesLook = 0.8), 2600);
			later(() => (julesLook = 0), 5000);
			later(() => {
				if (!trouble) julesAwake = false;
			}, 6800);
		} else if (moment === 'sparkle') {
			sparkleMoment = true;
			later(() => (sparkleMoment = false), 24000);
		}
	}

	function scheduleMoments(first = false) {
		later(
			() => {
				const moment = nextMoment();
				if (moment) void play(moment);
				scheduleMoments();
			},
			first ? between(9000, 16000) : between(40000, 80000)
		);
	}

	function startAll() {
		julesAwake = trouble;
		julesLook = trouble ? -0.8 : 0;
		mimiLookX = trouble ? -0.8 : 0.5;
		if (!motion) {
			gastonX = trouble ? SIGN_SPOT : 1040;
			gastonLook = trouble ? -0.8 : 0;
			return;
		}
		if (trouble) toSignSpot();
		else later(stroll, 2000);
		scheduleMoments(true);
	}

	// (Re)start the cast whenever the trouble flag or the pause changes.
	$effect(() => {
		void trouble;
		const hidden = paused;
		untrack(() => {
			stopAll();
			if (!hidden) startAll();
		});
		return () => untrack(stopAll);
	});

	// Lit windows change now and then while the city is lit.
	$effect(() => {
		if (!lit || paused || !motion) return;
		const timer = setInterval(() => (windowSeed += 1), 120_000);
		return () => clearInterval(timer);
	});

	// A new problem: everyone startles, and a few feathers drift down.
	let lastStartle = untrack(() => startle);
	let featherId = 0;
	$effect(() => {
		const value = startle;
		if (value === lastStartle) return;
		lastStartle = value;
		untrack(() => {
			startled = true;
			setTimeout(() => (startled = false), 1800);
			if (!motion) return;
			feathers = Array.from({ length: 4 }, (_, i) => ({
				id: featherId++,
				x: gastonX + (i - 1.5) * 26,
				drift: Math.round(between(-40, 40)),
				delay: i * 260
			}));
			setTimeout(() => (feathers = []), 7000);
		});
	});

	const gastonEyes = $derived(startled ? 'startled' : 'open');
</script>

<div
	class="scene {className}"
	class:scene--paused={paused}
	class:scene--still={!motion}
	class:p-down={active === 'down'}
	class:p-up={active === 'up'}
	{style}
	bind:clientWidth={boxW}
	bind:clientHeight={boxH}
	aria-hidden="true"
>
	{#if scale > 0}
		<div
			class="stage"
			style:transform="translate({offsetX}px, {offsetY}px) scale({scale})"
		>
			<div class="sky"></div>

			<svg class="layer stars" class:stars--on={starsOn} viewBox="0 0 {STAGE_W} {STAGE_H}">
				{#each STARS as star, i (i)}
					<circle
						cx={star.x}
						cy={star.y}
						r={star.r}
						fill="var(--star)"
						class:twinkle={star.twinkle}
						style:animation-delay="-{star.delay}ms"
					/>
				{/each}
			</svg>

			<div
				class="celestial"
				class:celestial--hidden={raining}
				style:transform="translate({body.x - 160}px, {body.y - 160}px)"
			>
				{#if body.body === 'sun'}
					<div class="sun"></div>
				{:else}
					<svg viewBox="0 0 320 320" class="moon">
						<circle cx="160" cy="160" r="110" fill="var(--sun-halo)" opacity="0.5" />
						<path d="M184 104 A64 64 0 1 0 214 206 A50 50 0 1 1 184 104 Z" fill="var(--moon)" />
					</svg>
				{/if}
			</div>

			{#each CLOUDS.slice(0, cloudCount) as cloud, i (i)}
				<div
					class="cloud"
					style:--still-x="{(i * 530 + 380) % 1700}px"
					style:top="{cloud.y}px"
					style:animation-duration="{cloud.dur}s"
					style:animation-delay="{cloud.delay}s"
				>
					<svg viewBox="0 0 300 110" style:width="{300 * cloud.s}px" style:height="{110 * cloud.s}px">
						<path
							d="M30 104 C2 104 0 66 30 62 C24 32 60 18 86 34 C98 6 152 0 170 30 C192 14 234 22 238 54 C270 52 292 78 276 104 Z"
							fill={mood === 'storm' ? 'var(--cloud-storm)' : 'var(--cloud)'}
						/>
					</svg>
				</div>
			{/each}

			{#if lit}
				<div class="glow beacon" style:left="{TOWER_TOP.x - 60}px" style:top="{TOWER_TOP.y - 60}px"></div>
			{/if}

			<!-- The city: Montmartre in the haze, far roofs, the Arc, the Opéra, the tower, the Haussmann row. -->
			<svg class="layer" viewBox="0 0 {STAGE_W} {STAGE_H}">
				<path d={BUTTE} fill="var(--mist-hill)" />
				<path d={SACRE_COEUR} fill="var(--mist)" />
				<path d={SACRE_COEUR_SHADE} fill="var(--mist-shade)" />
				<path d={FAR_BACK} fill="var(--far-2)" />
				<path d={FAR_FRONT} fill="var(--far)" />
				<path d={ARC} fill="var(--mist)" fill-rule="evenodd" />
				<path d={ARC_RELIEFS} fill="var(--mist-shade)" />

				<path d={OPERA.gable} fill="var(--copper-dark)" />
				<path d={OPERA.dome} fill="var(--copper)" />
				<path d={OPERA.ribs} fill="none" stroke="var(--copper-rib)" stroke-width="2" />
				<path d={OPERA.facade} fill="var(--dome)" />
				<path d={OPERA.shade} fill="var(--opera-shade)" />
				<path d={OPERA.columns} fill="var(--opera-light)" />
				<path d={OPERA.windows} fill="var(--window)" />
				{#if lit}
					<path class="lit" d={OPERA.windows} fill="var(--window-lit)" />
				{/if}
				<path d={OPERA.gilt} fill="var(--gilt)" />

				<path d={TOWER} fill="var(--tower)" fill-rule="evenodd" />
				<path d={TOWER_LATTICE} fill="none" stroke="var(--tower-line)" stroke-width="2.4" stroke-linecap="round" />
				{#if sparkling}
					<g class="sparkle">
						{#each TOWER_SPARKS as spark, i (i)}
							<circle cx={spark.x} cy={spark.y} r="3.2" fill="#fff6dc" style:animation-delay="{spark.delay}ms" />
						{/each}
					</g>
				{/if}

				<path d={HAUSSMANN.roof} fill="var(--roof)" />
				<path d={HAUSSMANN.chimneys} fill="var(--roof)" />
				<path d={HAUSSMANN.facade} fill="var(--facade)" />
				<path d={HAUSSMANN.shade} fill="var(--facade-shade)" />
				<g fill="var(--window)">
					{#each HAUSSMANN.windows as w, i (i)}
						<rect x={w.x} y={w.y} width={w.w} height={w.h} rx="2" />
					{/each}
				</g>
				<g fill="var(--window-lit)">
					{#each HAUSSMANN.windows as w, i (i)}
						{#if litSet.has(i)}
							<rect class="lit" x={w.x} y={w.y} width={w.w} height={w.h} rx="2" />
						{/if}
					{/each}
				</g>
			</svg>
			<!-- Pulse gesture: replayed over the landmark whenever `pulse.at` changes. -->
			{#if active}
				{#key playKey}
					<svg class="layer gest" viewBox="0 0 {STAGE_W} {STAGE_H}" fill="none">
						{#if active === 'down'}
							<path class="g-dim g-dim--down" d={TOWER} fill-rule="evenodd" />
						{:else}
							{#if active === 'up'}<path class="g-dim g-dim--up" d={TOWER} fill-rule="evenodd" />{/if}
							{#each (active === 'up' ? TOWER_SPARKS.filter((_, k) => k % 2 === 0) : TOWER_SPARKS) as spark, i (i)}
								<circle class="g-spark" cx={spark.x} cy={spark.y} r="3.4" fill="#fff6dc" style:animation-delay="{500 + spark.delay}ms" />
							{/each}
							{#if active === 'resolved'}
								<g transform="translate({TOWER_TOP.x} {TOWER_TOP.y + 8})">
									<polygon class="g-sweep" points="0,0 -30,-460 30,-460" />
								</g>
							{/if}
						{/if}
					</svg>
				{/key}
			{/if}

			{#if balloonOn}
				<div class="mover" bind:this={balloonEl}>
					<svg viewBox="0 0 80 190" class="balloon">
						<path d="M40 92 C36 120 46 140 38 188" fill="none" stroke="var(--pg-line, #1e2640)" stroke-width="2.5" opacity="0.6" />
						<ellipse cx="40" cy="46" rx="34" ry="42" fill="var(--balloon)" />
						<ellipse cx="28" cy="32" rx="8" ry="13" fill="#fff" opacity="0.35" />
						<path d="M34 86 L46 86 L40 94 Z" fill="var(--balloon)" />
					</svg>
				</div>
			{/if}

			{#if flyer}
				<div class="mover" bind:this={flyerEl}>
					<WallPigeon flap baguette={flyer.baguette} lookX={-0.8} class="flyer" blinkOffset={2} />
				</div>
			{/if}

			{#if lit}
				<div class="glow lamp-glow" style:left="1690px" style:top="668px"></div>
			{/if}

			<!-- Our rooftop: the parapet, the flower box, Mimi's croissant, the lamp post. -->
			<svg class="layer" viewBox="0 0 {STAGE_W} {STAGE_H}">
				<!-- the parapet and the zinc below it -->
				<rect x="0" y={LEDGE_Y - 10} width={STAGE_W} height="16" fill="var(--near-top)" />
				<rect x="0" y={LEDGE_Y + 6} width={STAGE_W} height={STAGE_H - LEDGE_Y} fill="var(--near)" />
				<path d={ZINC_SEAMS} stroke="var(--seam)" stroke-width="3" />

				<!-- flower box: geraniums in a slatted planter -->
				<path d={PLANTER.stems} fill="none" stroke="var(--leaf)" stroke-width="3.5" stroke-linecap="round" />
				<path d={PLANTER.leaves} fill="var(--leaf)" />
				<path d={PLANTER.petals} fill="var(--bloom)" />
				<path d={PLANTER.hearts} fill="var(--bloom-heart)" />
				<path d={PLANTER.box} fill="var(--pot)" />
				<path d={PLANTER.slats} fill="none" stroke="var(--pot-line)" stroke-width="2.5" />
				<path d={PLANTER.rim} fill="var(--pot-rim)" />

				<!-- Mimi's croissant -->
				<g fill="var(--pastry, #d9a35b)" stroke="var(--pg-line, #1e2640)" stroke-width="3.5" stroke-linejoin="round">
					{#each CROISSANT.lobes as lobe, i (i)}
						<path d={lobe} />
					{/each}
				</g>
				<path d={CROISSANT.shine} fill="none" stroke="var(--pastry-shine, #f1c983)" stroke-width="3" stroke-linecap="round" />
				<path d={CROISSANT.crumbs} fill="var(--pastry, #d9a35b)" />

				<!-- lamp post on the parapet, lantern lit after dark -->
				<path d={LAMP_POST} fill="var(--lamp)" />
				<path d="M1786 806 L1814 806 L1810 796 L1790 796 Z" fill="var(--lamp)" />
				<path d="M1782 796 L1818 796 L1824 758 L1776 758 Z" fill={lit ? 'var(--window-lit)' : 'var(--window)'} stroke="var(--lamp)" stroke-width="5" stroke-linejoin="round" />
				<path d="M1770 760 L1830 760 L1800 744 Z" fill="var(--lamp)" />
			</svg>

			<!-- Smoke from a chimney of the row, slow and pale. -->
			<div class="smoke" style:left="{SMOKE_AT.x - 8}px" style:top="{SMOKE_AT.y - 48}px">
				<span></span><span></span><span></span>
			</div>

			{#if crumbOn}
				<div class="mover" bind:this={crumbEl}>
					<svg viewBox="0 0 14 14" class="crumb"><circle cx="7" cy="7" r="6" fill="var(--pastry, #d9a35b)" /></svg>
				</div>
			{/if}

			<!-- Mimi, nibbling her croissant (an umbrella when it rains). -->
			<div class="cast" style:left="1520px" style:top="{LEDGE_Y + 6 - 175}px">
				<div class="pecker" class:pecker--busy={mimiNibbling}>
					<WallPigeon
						class="mimi"
						lookX={mimiLookX}
						lookY={mimiNibbling ? 0.6 : mimiLookY}
						eyes={startled ? 'startled' : 'open'}
						umbrella={raining}
						blinkOffset={3.1}
					/>
				</div>
			</div>

			<!-- Crumbs fly off the croissant at each of Mimi's pecks. -->
			{#if mimiNibbling && motion}
				<div class="nibbles" style:left="{CROISSANT_AT.x - 58}px" style:top="{CROISSANT_AT.y - 24}px">
					<span style:--dx="-14px"></span><span style:--dx="4px"></span><span style:--dx="-26px"></span>
				</div>
			{/if}

			<!-- Jules, on the lamp: asleep, unless something is wrong. -->
			<div class="cast" style:left="1745px" style:top="{744 + 4 - 137}px">
				<div class="napper" class:napper--asleep={!julesAwake && !startled}>
					<WallPigeon class="jules" eyes={julesAwake || startled ? (startled ? 'startled' : 'open') : 'closed'} lookX={julesLook} lookY={julesAwake ? 0.2 : 0} blinkOffset={5.4} />
				</div>
				{#if !julesAwake && !startled}
					<svg class="zzz" viewBox="0 0 80 120">
						<text x="20" y="100">z</text>
						<text x="20" y="100">z</text>
						<text x="20" y="100">Z</text>
					</svg>
				{/if}
			</div>

			<!-- Gaston, in the beret: strolls, pecks, tips his hat, holds the sign. -->
			<div
				class="cast stroller"
				style:transform="translateX({gastonX - 75}px)"
				style:transition-duration="{gastonWalkMs}ms"
				style:top="{LEDGE_Y + 6 - 187}px"
			>
				<div class="waddle" class:waddle--on={gastonWalking} class:peck--on={gastonPeck}>
					<WallPigeon
						class="gaston"
						hat
						tip={gastonTip}
						lookX={gastonLook}
						lookY={trouble ? -0.3 : 0}
						eyes={gastonEyes}
						blinkOffset={0.7}
					/>
				</div>
			</div>

			{#each feathers as feather (feather.id)}
				<div class="feather" style:left="{feather.x}px" style:top="{LEDGE_Y - 150}px" style:--drift="{feather.drift}px" style:animation-delay="{feather.delay}ms">
					<svg viewBox="0 0 20 40"><path d="M10 2 C18 12 18 28 10 38 C2 28 2 12 10 2 Z" fill="var(--pg-body, #6f83a3)" /></svg>
				</div>
			{/each}

			{#if raining}
				<div class="rain">
					<svg viewBox="0 0 1920 1620">
						<path d={RAIN} stroke="var(--rain)" stroke-width="2.4" stroke-linecap="round" />
					</svg>
				</div>
				<div class="veil"></div>
			{/if}
		</div>
	{/if}
</div>

<style>
	@property --sky-top {
		syntax: '<color>';
		inherits: true;
		initial-value: #b8d2ea;
	}
	@property --sky-bottom {
		syntax: '<color>';
		inherits: true;
		initial-value: #eef0ea;
	}

	.scene {
		position: absolute;
		inset: 0;
		overflow: hidden;
		pointer-events: none;
		contain: strict;
		background: var(--sky-bottom);
		/* The hour changes the sky over a minute: a slow fade, never a cut. */
		transition:
			--sky-top 60s linear,
			--sky-bottom 60s linear;
	}
	.stage {
		position: absolute;
		left: 0;
		top: 0;
		width: 1920px;
		height: 1080px;
		transform-origin: 0 0;
	}
	.sky {
		position: absolute;
		inset: 0;
		background: linear-gradient(to bottom, var(--sky-top) 0%, var(--sky-bottom) 78%);
	}
	.layer {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
	}

	.stars {
		opacity: 0;
		transition: opacity 30s linear;
	}
	.stars--on {
		opacity: 1;
	}
	.twinkle {
		animation: twinkle 7s ease-in-out infinite;
	}
	@keyframes twinkle {
		50% {
			opacity: 0.25;
		}
	}

	.celestial {
		position: absolute;
		left: 0;
		top: 0;
		width: 320px;
		height: 320px;
		transition:
			transform 60s linear,
			opacity 20s ease;
	}
	.sun {
		position: absolute;
		inset: 0;
		border-radius: 50%;
		background: radial-gradient(circle, var(--sun) 0 22%, var(--sun-halo) 23%, transparent 62%);
	}
	.moon {
		width: 100%;
		height: 100%;
	}

	.cloud {
		position: absolute;
		left: 0;
		animation-name: drift;
		animation-timing-function: linear;
		animation-iteration-count: infinite;
		will-change: transform;
	}
	.cloud svg {
		display: block;
	}
	@keyframes drift {
		from {
			transform: translateX(-460px);
		}
		to {
			transform: translateX(2000px);
		}
	}

	.glow {
		position: absolute;
		width: 120px;
		height: 120px;
		border-radius: 50%;
		background: radial-gradient(circle, var(--glow) 0%, transparent 70%);
	}
	.lamp-glow {
		width: 220px;
		height: 220px;
	}
	.celestial--hidden {
		opacity: 0;
	}
	.beacon {
		animation: breathe 6s ease-in-out infinite;
	}
	.lamp-glow {
		animation: breathe 9s ease-in-out infinite;
	}
	@keyframes breathe {
		50% {
			opacity: 0.55;
		}
	}
	.sparkle circle {
		opacity: 0;
		animation: sparkle 2.6s ease-in-out infinite;
	}
	@keyframes sparkle {
		0%,
		100% {
			opacity: 0;
		}
		50% {
			opacity: 0.85;
		}
	}
	.lit {
		animation: lamp-on 4s ease both;
	}
	@keyframes lamp-on {
		from {
			opacity: 0;
		}
	}

	.mover {
		position: absolute;
		left: 0;
		top: 0;
		will-change: transform;
	}
	.mover :global(.flyer) {
		display: block;
		width: 120px;
	}
	.balloon {
		display: block;
		width: 60px;
		animation: sway 7s ease-in-out infinite;
		transform-origin: 50% 100%;
	}
	@keyframes sway {
		0%,
		100% {
			transform: rotate(-4deg);
		}
		50% {
			transform: rotate(4deg);
		}
	}
	.crumb {
		display: block;
		width: 12px;
	}

	.smoke {
		position: absolute;
		width: 120px;
		height: 60px;
	}
	.smoke span {
		position: absolute;
		left: 0;
		bottom: 0;
		width: 44px;
		height: 44px;
		border-radius: 50%;
		background: radial-gradient(circle, var(--smoke), transparent 70%);
		opacity: 0;
		animation: puff 12s ease-out infinite;
	}
	.smoke span:nth-child(2) {
		animation-delay: -4s;
	}
	.smoke span:nth-child(3) {
		animation-delay: -8s;
	}
	@keyframes puff {
		0% {
			transform: translate(0, 0) scale(0.5);
			opacity: 0;
		}
		20% {
			opacity: 0.8;
		}
		100% {
			transform: translate(46px, -170px) scale(2.2);
			opacity: 0;
		}
	}

	.cast {
		position: absolute;
		left: 0;
	}
	.cast :global(.gaston) {
		display: block;
		width: 150px;
	}
	.cast :global(.mimi) {
		display: block;
		width: 140px;
	}
	.cast :global(.jules) {
		display: block;
		width: 110px;
	}
	.stroller {
		transition-property: transform;
		transition-timing-function: linear;
	}
	.waddle,
	.pecker,
	.napper {
		transform-origin: 50% 100%;
	}
	.waddle--on {
		animation: waddle 1.1s ease-in-out infinite;
	}
	@keyframes waddle {
		0%,
		100% {
			transform: rotate(-4deg) translateY(0);
		}
		25% {
			transform: rotate(0deg) translateY(-5px);
		}
		50% {
			transform: rotate(4deg) translateY(0);
		}
		75% {
			transform: rotate(0deg) translateY(-5px);
		}
	}
	.peck--on {
		animation: peck 1.4s ease-in-out;
	}
	.pecker--busy {
		animation: peck-loop 8s ease-in-out infinite;
	}
	@keyframes peck {
		30%,
		60% {
			transform: rotate(16deg) translateY(10px);
		}
	}
	@keyframes peck-loop {
		0%,
		62%,
		100% {
			transform: none;
		}
		68% {
			transform: rotate(26deg) translate(12px, 12px);
		}
		73% {
			transform: none;
		}
		79% {
			transform: rotate(26deg) translate(12px, 12px);
		}
		84% {
			transform: none;
		}
	}
	/* Crumbs hop off the croissant in step with the pecks (68 % and 79 % of peck-loop). */
	.nibbles {
		position: absolute;
		width: 10px;
		height: 10px;
	}
	.nibbles span {
		position: absolute;
		left: 0;
		top: 0;
		width: 6px;
		height: 6px;
		border-radius: 2px;
		background: var(--pastry, #d9a35b);
		opacity: 0;
		animation: nibble 8s ease-out infinite;
	}
	.nibbles span:nth-child(2) {
		width: 5px;
		height: 5px;
		animation-delay: 60ms;
	}
	.nibbles span:nth-child(3) {
		width: 4px;
		height: 4px;
		animation-delay: 120ms;
	}
	@keyframes nibble {
		0%,
		67% {
			opacity: 0;
			transform: translate(0, 0);
		}
		69.5% {
			opacity: 1;
			transform: translate(var(--dx), -20px);
		}
		73.5% {
			opacity: 0;
			transform: translate(calc(var(--dx) * 1.7), 8px);
		}
		76%,
		78% {
			opacity: 0;
			transform: translate(0, 0);
		}
		80.5% {
			opacity: 1;
			transform: translate(calc(var(--dx) * -0.6), -18px);
		}
		84.5%,
		100% {
			opacity: 0;
			transform: translate(calc(var(--dx) * -1.1), 8px);
		}
	}
	/* Asleep: a slow breath, the chest rising. */
	.napper--asleep {
		animation: snore 4.5s ease-in-out infinite;
	}
	@keyframes snore {
		50% {
			transform: scale(1.04, 0.97);
		}
	}
	.zzz {
		position: absolute;
		left: 66px;
		top: -30px;
		width: 80px;
		overflow: visible;
	}
	.zzz text {
		font-size: 30px;
		font-weight: 700;
		fill: var(--c-ink-2);
		opacity: 0;
		animation: zzz 7.5s ease-out infinite;
	}
	.zzz text:nth-child(2) {
		animation-delay: -2.5s;
	}
	.zzz text:nth-child(3) {
		animation-delay: -5s;
	}
	@keyframes zzz {
		0% {
			transform: translate(0, 0) scale(0.6);
			opacity: 0;
		}
		25% {
			opacity: 0.75;
		}
		100% {
			transform: translate(34px, -80px) scale(1.15);
			opacity: 0;
		}
	}

	.feather {
		position: absolute;
		width: 14px;
		opacity: 0;
		animation: feather 6s ease-in-out forwards;
	}
	@keyframes feather {
		0% {
			opacity: 0;
			transform: translate(0, 0) rotate(0deg);
		}
		10% {
			opacity: 0.9;
		}
		100% {
			opacity: 0;
			transform: translate(var(--drift), 150px) rotate(160deg);
		}
	}

	.rain {
		position: absolute;
		left: 0;
		top: -540px;
		width: 1920px;
		height: 1620px;
		animation: rain 9s linear infinite;
	}
	.rain svg {
		width: 100%;
		height: 100%;
		display: block;
	}
	@keyframes rain {
		from {
			transform: translateY(0);
		}
		to {
			transform: translateY(540px);
		}
	}
	.veil {
		position: absolute;
		inset: 0;
		background: var(--veil);
		animation: veil-in 20s ease both;
	}
	@keyframes veil-in {
		from {
			opacity: 0;
		}
	}

	/* A hidden tab: everything holds its breath. */
	.scene--paused :global(*) {
		animation-play-state: paused !important;
	}
	/* The pulse gesture: a dark veil on the landmark, light coming back, sparkles. */
	.gest {
		pointer-events: none;
	}
	.g-dim {
		fill: #060a1a;
		opacity: 0;
	}
	.g-dim--down {
		animation: g-blackout 5.2s ease-out both;
	}
	.g-dim--up {
		animation: g-relight 2.6s ease-out both;
	}
	.g-spark,
	.g-ring,
	.g-ray,
	.g-petal,
	.g-sweep {
		transform-box: fill-box;
		transform-origin: center;
		opacity: 0;
	}
	.g-spark {
		animation: g-spark 2.4s ease-in-out both;
	}
	.g-ring {
		fill: none;
		stroke: #ffe9a8;
		stroke-width: 4;
		animation: g-ring 2.8s ease-out both;
	}
	@keyframes g-blackout {
		0% {
			opacity: 0;
		}
		6% {
			opacity: 0.7;
		}
		11% {
			opacity: 0.2;
		}
		16%,
		82% {
			opacity: 0.72;
		}
		100% {
			opacity: 0;
		}
	}
	@keyframes g-relight {
		0% {
			opacity: 0.72;
		}
		12% {
			opacity: 0;
		}
		20% {
			opacity: 0.6;
		}
		34% {
			opacity: 0;
		}
		42% {
			opacity: 0.3;
		}
		56%,
		100% {
			opacity: 0;
		}
	}
	@keyframes g-spark {
		0%,
		100% {
			opacity: 0;
			transform: scale(0.2);
		}
		40% {
			opacity: 1;
			transform: scale(1.5);
		}
		70% {
			opacity: 0.6;
			transform: scale(0.9);
		}
	}
	@keyframes g-ring {
		0% {
			opacity: 0.9;
			transform: scale(0.6);
		}
		100% {
			opacity: 0;
			transform: scale(5);
		}
	}
	.g-sweep {
		fill: #ffe9a8;
		transform-origin: 50% 100%;
		animation: g-sweep 6s ease-in-out both;
	}
	@keyframes g-sweep {
		0% {
			opacity: 0;
			transform: rotate(-50deg);
		}
		12%,
		88% {
			opacity: 0.4;
		}
		50% {
			transform: rotate(50deg);
		}
		100% {
			opacity: 0;
			transform: rotate(-50deg);
		}
	}

	/* Reduced motion: a still picture in the right pose. */
	.scene--still :global(*) {
		animation: none !important;
		transition: none !important;
	}
	.scene--still .cloud {
		transform: translateX(var(--still-x));
	}
	@media (prefers-reduced-motion: reduce) {
		.scene :global(*) {
			animation: none !important;
			transition: none !important;
		}
	}
</style>
