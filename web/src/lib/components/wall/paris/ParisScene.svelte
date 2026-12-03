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
	 * stops strolling and holds up a sign with the number of problems while
	 * looking at the list, the napper wakes up. A new problem startles everyone once.
	 *
	 * Motion is constant and gentle: drifting clouds, a stroll,
	 * pecks, blinks, a snore. Every 40–80 s one small moment plays (a fly-by,
	 * a baguette delivery, a red balloon, a hat tip, the
	 * napper waking for a look around, the tower sparkling at night). All of
	 * it is transform and opacity on small layers; nothing flashes. Hidden
	 * tabs pause everything; reduced motion freezes the scene in a still pose.
	 */
	import { tick, untrack } from 'svelte';
	import { reducedMotion } from '#lib/ui/index.js';
	import WallPigeon from './WallPigeon.svelte';
	import {
		STAGE_W,
		STAGE_H,
		LEDGE_Y,
		QUAY_SHIFT,
		FAR_BACK,
		FAR_FRONT,
		INVALIDES,
		INVALIDES_DETAIL,
		ARC,
		ARC_LIGHTS,
		TOWER,
		TOWER_LATTICE,
		TOWER_SPARKS,
		TOWER_TOP,
		HAUSSMANN,
		ZINC_SEAMS,
		STARS,
		RAIN,
		SNOW,
		FIREWORKS,
		BURST_RAYS,
		litWindows
	} from './geometry';
	import {
		isSparkleMinute,
		windowRatio,
		flipWindows,
		moonCycle,
		moonIllumination,
		moonPath,
		moonAt,
		seasonOf,
		nextStreak,
		fireworksDue,
		parseStored
	} from './events';
	import {
		phaseAt,
		cyclePhaseAt,
		isLit,
		celestialAt,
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
	// The dark wall's sky loops dusk, night, dawn, golden hour every 25 min (a fixed night when motion is reduced).
	const cycle = $derived(cyclePhaseAt(minute));
	const phase = $derived(theme === 'dark' ? (motion ? cycle.phase : 'night') : phaseAt(minute));
	// The dark wall is a night picture at every hour: the real hour only tints the sky.
	const lit = $derived(theme === 'dark' || isLit(phase));
	const body = $derived(theme === 'dark' ? { ...moonAt(minute), body: 'moon' as const } : celestialAt(minute));
	const moonCyc = $derived(moonCycle(minute));
	const moonShape = $derived(moonPath(moonCyc));
	const moonLight = $derived(moonIllumination(moonCyc));
	const season = $derived(seasonOf(minute));
	const style = $derived(sceneStyle(theme, phase, mood, theme === 'dark' && motion ? { phase: cycle.next, t: cycle.t } : undefined));
	const starsOn = $derived(theme === 'dark' || phase === 'night' || phase === 'dusk' || (theme !== 'light' && phase === 'dawn'));

	// Windows come and go a few at a time; after 01:00 most of them go dark until 06:00.
	const WINDOWS = HAUSSMANN.windows.length;
	const windowBase = $derived(theme === 'dark' ? 0.2 : phase === 'night' ? 0.18 : 0.3);
	const ratio = $derived(windowRatio(minute, windowBase));
	let windowSet = $state.raw<Set<number>>(new Set());
	const litSet = $derived(windowSet);
	$effect(() => {
		const r = ratio;
		windowSet = lit ? litWindows(1 + Math.floor(Math.random() * 1000), WINDOWS, r) : new Set();
	});
	$effect(() => {
		if (!lit || paused || !motion) return;
		const r = ratio;
		const timer = setInterval(() => {
			windowSet = flipWindows(windowSet, WINDOWS, r, 1 + Math.floor(Math.random() * 3));
		}, 3500);
		return () => clearInterval(timer);
	});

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

	/** Jules naps on the lamp post, which stands on the parapet; this is the top of its lantern. */
	const LAMP_TOP = 664 + QUAY_SHIFT;
	let julesAwake = $state(false);
	let julesLook = $state(0);

	let startled = $state(false);
	let sparkleMoment = $state(false);
	const sparkling = $derived(lit && (sparkleMoment || isSparkleMinute(minute)));

	/** One-off props for the moments. */
	let flyer = $state<null | { baguette: boolean }>(null);
	let balloonOn = $state(false);
	let feathers = $state<{ id: number; x: number; drift: number; delay: number }[]>([]);
	let flyerEl = $state<HTMLDivElement | null>(null);
	let flyerBackEl = $state<HTMLDivElement | null>(null);
	let balloonEl = $state<HTMLDivElement | null>(null);

	/** Ambient moments: a shooting star, a plane, a barge, a cat on a roof, a flickering lamp. */
	let star = $state<null | { x: number; y: number }>(null);
	let plane = $state<null | { dir: 1 | -1; y: number }>(null);
	let barge = $state<null | { dir: 1 | -1 }>(null);
	let cat = $state<null | { x: number; y: number; run: number }>(null);
	let lampFlicker = $state(false);
	let planeEl = $state<HTMLDivElement | null>(null);
	let bargeEl = $state<HTMLDivElement | null>(null);
	/** String lights along the barge (Christmas): bulbs on a swag over the cabin. */
	const BULB_COLORS = ['#ff5a5a', '#ffd36b', '#6bd0ff', '#7dff9b'];
	const BULBS = Array.from({ length: 11 }, (_, i) => {
		const t = i / 10;
		return { x: 24 + 292 * t, y: 60 - 30 * Math.sin(Math.PI * t), color: BULB_COLORS[i % 4], delay: (i % 4) * 0.35 };
	});
	const BARGE_H = 90;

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
		gastonTip = false;
		gastonPeck = false;
		sparkleMoment = false;
		julesAwake = trouble;
		star = null;
		plane = null;
		barge = null;
		cat = null;
		lampFlicker = false;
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
	 * The fly-by, one readable loop: down from the sky towards the problems, just
	 * past the right edge of their panel, back over the city and behind the tower
	 * (smaller: farther away), then down under the lamp's light and off the stage.
	 * Translate is the 120 × 150 pigeon's top-left; scale is about its centre.
	 */
	const FLIGHT: Keyframe[] = [
		{ transform: 'translate(840px, -260px) rotate(-10deg) scale(1)', offset: 0 },
		{ transform: 'translate(700px, 285px) rotate(-6deg) scale(1.1)', offset: 0.12 },
		{ transform: 'translate(640px, 465px) rotate(-2deg) scale(1.15)', offset: 0.2 },
		{ transform: 'translate(760px, 555px) rotate(6deg) scale(1)', offset: 0.28 },
		{ transform: 'translate(950px, 565px) rotate(4deg) scale(0.75)', offset: 0.35 },
		{ transform: 'translate(1080px, 561px) rotate(2deg) scale(0.62)', offset: 0.42 },
		{ transform: 'translate(1260px, 585px) rotate(4deg) scale(0.68)', offset: 0.49 },
		{ transform: 'translate(1330px, 620px) rotate(8deg) scale(0.76)', offset: 0.53 },
		{ transform: 'translate(1560px, 745px) rotate(8deg) scale(0.95)', offset: 0.66 },
		{ transform: 'translate(1740px, 830px) rotate(2deg) scale(1.05)', offset: 0.78 },
		{ transform: 'translate(2160px, 785px) rotate(-6deg) scale(1.1)', offset: 1 }
	];
	/** The stretch flown behind the tower (clear of it at both ends). */
	const BEHIND: [number, number] = [0.35, 0.51];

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
			const duration = 22000;
			// The same flight on two copies: the one behind the city is shown only
			// while the pigeon passes behind the tower, the front one the rest of the way.
			const shown = (behind: boolean): Keyframe[] => [
				{ opacity: behind ? 0 : 1, offset: 0 },
				{ opacity: behind ? 0 : 1, offset: BEHIND[0] - 0.0001 },
				{ opacity: behind ? 1 : 0, offset: BEHIND[0] },
				{ opacity: behind ? 1 : 0, offset: BEHIND[1] - 0.0001 },
				{ opacity: behind ? 0 : 1, offset: BEHIND[1] },
				{ opacity: behind ? 0 : 1, offset: 1 }
			];
			const options: KeyframeAnimationOptions = { duration, easing: 'linear', fill: 'forwards' };
			void animate(flyerBackEl, shown(true), options);
			void animate(flyerBackEl, FLIGHT, options);
			void animate(flyerEl, shown(false), options);
			await animate(flyerEl, FLIGHT, options);
			if (mine === epoch) flyer = null;
		} else if (moment === 'balloon') {
			balloonOn = true;
			await tick();
			await animate(
				balloonEl,
				[
					{ transform: 'translate(1560px, 1065px)' },
					{ transform: 'translate(1680px, 520px)', offset: 0.45 },
					{ transform: 'translate(1880px, -260px)' }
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

	/** Runs `fn` every `min`–`max` ms, the first time after `first` ms. */
	function every(first: [number, number], min: number, max: number, fn: () => void) {
		const again = () => later(() => {
			fn();
			again();
		}, between(min, max));
		later(() => {
			fn();
			again();
		}, between(first[0], first[1]));
	}

	function ambient() {
		const MIN = 60_000;
		every([40_000, 120_000], 5 * MIN, 10 * MIN, () => {
			if (!starsOn) return;
			star = { x: Math.round(between(300, 1500)), y: Math.round(between(40, 260)) };
			later(() => (star = null), 1500);
		});
		every([60_000, 150_000], 4 * MIN, 8 * MIN, () => {
			if (plane) return;
			const dir = Math.random() < 0.5 ? 1 : -1;
			plane = { dir, y: Math.round(between(80, 200)) };
			const mine = epoch;
			void tick().then(async () => {
				await animate(
					planeEl,
					[
						{ transform: `translate(${dir > 0 ? -140 : 2060}px, 0px)` },
						{ transform: `translate(${dir > 0 ? 2060 : -140}px, -36px)` }
					],
					{ duration: 90_000, easing: 'linear', fill: 'forwards' }
				);
				if (mine === epoch) plane = null;
			});
		});
		every([30_000, 80_000], 8 * MIN, 15 * MIN, () => {
			if (barge) return;
			const dir = Math.random() < 0.5 ? 1 : -1;
			barge = { dir };
			const mine = epoch;
			void tick().then(async () => {
				await animate(
					bargeEl,
					[
						{ transform: `translateX(${dir > 0 ? -380 : 1960}px)` },
						{ transform: `translateX(${dir > 0 ? 1960 : -380}px)` }
					],
					{ duration: 60_000, easing: 'linear', fill: 'forwards' }
				);
				if (mine === epoch) barge = null;
			});
		});
		every([45_000, 100_000], 3 * MIN, 6 * MIN, () => {
			if (cat) return;
			const spots = HAUSSMANN.spots.filter((spot) => spot.x > 760);
			if (spots.length === 0) return;
			const spot = spots[Math.floor(Math.random() * spots.length)];
			cat = { x: spot.x, y: spot.y, run: spot.run };
			later(() => (cat = null), 17_000);
		});
		every([50_000, 120_000], 60_000, 150_000, () => {
			lampFlicker = true;
			later(() => (lampFlicker = false), 1100);
		});
	}

	function startAll() {
		julesAwake = trouble;
		julesLook = trouble ? -0.8 : 0;
		if (!motion) {
			gastonX = trouble ? SIGN_SPOT : 1040;
			gastonLook = trouble ? -0.8 : 0;
			return;
		}
		if (trouble) toSignSpot();
		else later(stroll, 2000);
		scheduleMoments(true);
		ambient();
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

	// All green again: the perched pigeons fly off together and come back a few seconds later.
	let departed = $state(false);
	let prevProblems = untrack(() => problems);
	let returnTimer: ReturnType<typeof setTimeout> | undefined;
	$effect(() => {
		const count = problems;
		untrack(() => {
			if (prevProblems > 0 && count === 0 && motion && !paused) {
				departed = true;
				clearTimeout(returnTimer);
				returnTimer = setTimeout(() => (departed = false), 6500);
			}
			prevProblems = count;
		});
	});

	// A whole day without a problem earns one fireworks show per streak (remembered per browser).
	const CALM_KEY = 'dumbmonit.wall.calmSince';
	const SHOW_KEY = 'dumbmonit.wall.fireworksFor';
	function readStored(key: string): number | null {
		try {
			return parseStored(localStorage.getItem(key));
		} catch {
			return null;
		}
	}
	function writeStored(key: string, value: number | null) {
		try {
			if (value === null) localStorage.removeItem(key);
			else localStorage.setItem(key, String(value));
		} catch {
			// Storage can be blocked: the streak then lives only until the page closes.
		}
	}
	let calmSince = readStored(CALM_KEY);
	let fireworksOn = $state(false);
	let fireworksTimer: ReturnType<typeof setTimeout> | undefined;
	$effect(() => {
		const count = problems;
		void minuteKey;
		const hidden = paused;
		untrack(() => {
			const at = Date.now();
			const next = nextStreak(calmSince, count, at);
			if (next !== calmSince) {
				calmSince = next;
				writeStored(CALM_KEY, next);
			}
			if (!hidden && motion && !fireworksOn && fireworksDue(calmSince, at, readStored(SHOW_KEY))) {
				writeStored(SHOW_KEY, calmSince);
				fireworksOn = true;
				fireworksTimer = setTimeout(() => (fireworksOn = false), 24_000);
			}
		});
	});
	$effect(() => () => {
		clearTimeout(returnTimer);
		clearTimeout(fireworksTimer);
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
						<circle cx="160" cy="160" r="110" fill="var(--sun-halo)" opacity={0.12 + 0.38 * moonLight} />
						<circle cx="160" cy="160" r="64" fill="var(--moon)" opacity="0.1" />
						<path d={moonShape} fill="var(--moon)" />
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

			<!-- The fly-by's far copy, behind the city: seen only while it passes behind the tower. -->
			{#if flyer}
				<div class="mover" style:opacity="0" bind:this={flyerBackEl}>
					<WallPigeon flap baguette={flyer.baguette} lookX={0.8} class="flyer" blinkOffset={2} />
				</div>
			{/if}

			<!-- A far plane with its red light, and a shooting star in the upper sky. -->
			{#if plane}
				<div class="mover" style:top="{plane.y}px" bind:this={planeEl}>
					<svg viewBox="0 0 60 20" class="plane" style:transform="scaleX({plane.dir})">
						<path d="M6 11 L46 11 L54 8 L46 8 L40 3 L34 3 L38 8 L10 8 L5 4 L2 4 L5 9 Z" fill="var(--far)" />
						<circle class="plane-light" cx="4" cy="11" r="2.2" fill="#ff4d4d" />
					</svg>
				</div>
			{/if}
			{#if star}
				<div class="shoot" style:left="{star.x}px" style:top="{star.y}px"></div>
			{/if}

			<!-- Fireworks, behind the tower. -->
			{#if fireworksOn}
				<svg class="layer" viewBox="0 0 {STAGE_W} {STAGE_H}">
					{#each FIREWORKS as fw, i (i)}
						<g transform="translate({fw.x} {fw.y})">
							<g class="burst" style:--s={fw.size} style:animation-delay="{fw.delay}ms">
								<path d={BURST_RAYS} stroke={fw.color} stroke-width="3.2" stroke-linecap="round" fill="none" vector-effect="non-scaling-stroke" />
							</g>
							<g class="burst" style:--s={fw.size * 0.6} style:animation-delay="{fw.delay + 180}ms">
								<path d={BURST_RAYS} stroke="#fff6dc" stroke-width="2.2" stroke-linecap="round" fill="none" vector-effect="non-scaling-stroke" transform="rotate(10)" />
							</g>
						</g>
					{/each}
				</svg>
			{/if}

			<!-- The city: far roofs, the Arc de Triomphe, the Invalides, the tower, the Haussmann row. -->
			<svg class="layer" viewBox="0 0 {STAGE_W} {STAGE_H}">
				<path d={FAR_BACK} fill="var(--far-2)" />
				<g transform="translate(0 {QUAY_SHIFT})">
					<path d={ARC} fill="var(--far)" fill-rule="evenodd" />
					{#if lit}
						{#each ARC_LIGHTS as light, i (i)}
							<circle class="arc-light" cx={light.x} cy={light.y} r="1.8" fill="var(--window-lit)" style:animation-delay="-{light.delay}ms" />
						{/each}
					{/if}
					<path d={INVALIDES} fill="var(--dome)" />
					<path d={INVALIDES_DETAIL} fill="var(--far)" opacity="0.45" />
				</g>
				<path d={FAR_FRONT} fill="var(--far)" />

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
				{#if cat}
					<!-- A cat on the roof: stretches, then slips behind the chimney. -->
					<g transform="translate({cat.x - cat.run} {cat.y})">
						<g class="cat" style:--run="{cat.run + 2}px">
							<path d="M0 -8 C-6 -10 -5 -19 -1 -18" fill="none" stroke="var(--roof)" stroke-width="2.4" stroke-linecap="round" />
							<ellipse cx="9" cy="-7" rx="9" ry="5.5" fill="var(--roof)" />
							<rect x="3" y="-4" width="2.6" height="4" fill="var(--roof)" />
							<rect x="13" y="-4" width="2.6" height="4" fill="var(--roof)" />
							<circle cx="20" cy="-12" r="5" fill="var(--roof)" />
							<path d="M16.5 -15.5 L17 -21 L20.5 -16.5 Z M20 -16.5 L23.5 -21 L24.5 -15 Z" fill="var(--roof)" />
							<circle cx="21.6" cy="-12.6" r="0.9" fill="var(--window-lit)" />
						</g>
					</g>
				{/if}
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
			<!-- A barge on the river, behind the quay wall; string lights at Christmas. -->
			{#if barge}
				<div class="mover" style:top="{LEDGE_Y - 10 - BARGE_H + 6}px" bind:this={bargeEl}>
					<svg viewBox="0 0 340 {BARGE_H}" class="barge" style:transform="scaleX({barge.dir})">
						<ellipse cx="170" cy="86" rx="176" ry="5" fill="rgb(140 170 220 / 0.2)" />
						<rect x="40" y="44" width="68" height="18" fill="#6a5a7a" stroke="var(--pg-line, #1e2640)" stroke-width="3" />
						<rect x="256" y="44" width="62" height="18" fill="#4f7a6a" stroke="var(--pg-line, #1e2640)" stroke-width="3" />
						<rect x="150" y="12" width="16" height="22" fill="#8a4a44" stroke="var(--pg-line, #1e2640)" stroke-width="3" />
						<rect x="114" y="32" width="132" height="8" fill="#2a3858" stroke="var(--pg-line, #1e2640)" stroke-width="3" />
						<rect x="120" y="38" width="120" height="24" fill="#56688f" stroke="var(--pg-line, #1e2640)" stroke-width="3" />
						{#each [0, 1, 2, 3, 4] as w (w)}
							<rect x={130 + w * 21} y="44" width="12" height="10" rx="2" fill="var(--window-lit)" />
						{/each}
						<path d="M10 62 L330 62 L312 84 L30 84 Z" fill="#34456b" stroke="var(--pg-line, #1e2640)" stroke-width="4" stroke-linejoin="round" />
						{#each [0, 1, 2, 3, 4, 5, 6] as h (h)}
							<circle cx={56 + h * 38} cy="73" r="4" fill="var(--window-lit)" />
						{/each}
						{#if season === 'christmas'}
							<path d="M24 60 Q170 -4 316 60" fill="none" stroke="var(--pg-line, #1e2640)" stroke-width="1.5" />
							{#each BULBS as bulb, i (i)}
								<circle class="bulb" cx={bulb.x} cy={bulb.y} r="4" fill={bulb.color} style:animation-delay="{bulb.delay}s" />
							{/each}
						{/if}
					</svg>
				</div>
			{/if}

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
					<WallPigeon flap baguette={flyer.baguette} lookX={0.8} class="flyer" blinkOffset={2} />
				</div>
			{/if}

			{#if lit}
				<div class="glow lamp-glow" class:flicker={lampFlicker} style:left="1690px" style:top="{LAMP_TOP - 76}px"></div>
			{/if}

			<!-- Our rooftop: the parapet, the lamp post. -->
			<svg class="layer" viewBox="0 0 {STAGE_W} {STAGE_H}">
				<!-- the parapet and the zinc below it -->
				<rect x="0" y={LEDGE_Y - 10} width={STAGE_W} height="16" fill="var(--near-top)" />
				<rect x="0" y={LEDGE_Y + 6} width={STAGE_W} height={STAGE_H - LEDGE_Y} fill="var(--near)" />
				<path d={ZINC_SEAMS} stroke="var(--seam)" stroke-width="3" />

				<!-- lamp post standing on the parapet, lantern lit after dark -->
				<g transform="translate(0 {LAMP_TOP - 744})">
					<path d="M1794 {LEDGE_Y - 22 - LAMP_TOP + 744} L1796 800 L1804 800 L1806 {LEDGE_Y - 22 - LAMP_TOP + 744} Z" fill="var(--lamp)" />
					<path d="M1786 806 L1814 806 L1810 796 L1790 796 Z" fill="var(--lamp)" />
					<path class:flicker={lampFlicker} d="M1782 796 L1818 796 L1824 758 L1776 758 Z" fill={lit ? 'var(--window-lit)' : 'var(--window)'} stroke="var(--lamp)" stroke-width="5" stroke-linejoin="round" />
					<path d="M1770 760 L1830 760 L1800 744 Z" fill="var(--lamp)" />
				</g>
				<path d="M1788 {LEDGE_Y - 10} L1812 {LEDGE_Y - 10} L1809 {LEDGE_Y - 24} L1791 {LEDGE_Y - 24} Z" fill="var(--lamp)" />
			</svg>

			<!-- Jules, on the lamp: asleep, unless something is wrong. -->
			<div class="cast" style:left="1745px" style:top="{LAMP_TOP + 4 - 137}px">
				<div class="shoo shoo--r" class:shoo--off={departed}>
					<div class="napper" class:napper--asleep={!julesAwake && !startled}>
						<WallPigeon class="jules" eyes={julesAwake || startled ? (startled ? 'startled' : 'open') : 'closed'} lookX={julesLook} lookY={julesAwake ? 0.2 : 0} blinkOffset={5.4} />
					</div>
				</div>
				{#if !julesAwake && !startled && !departed}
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
				<div class="shoo shoo--l" class:shoo--off={departed}>
				<div class="waddle" class:waddle--on={gastonWalking} class:peck--on={gastonPeck}>
					<WallPigeon
						class="gaston"
						fish={season === 'aprilfool'}
						hat
						tip={gastonTip}
						lookX={gastonLook}
						lookY={trouble ? -0.3 : 0}
						eyes={gastonEyes}
						blinkOffset={0.7}
					/>
				</div>
				</div>
			</div>

			{#each feathers as feather (feather.id)}
				<div class="feather" style:left="{feather.x}px" style:top="{LEDGE_Y - 150}px" style:--drift="{feather.drift}px" style:animation-delay="{feather.delay}ms">
					<svg viewBox="0 0 20 40"><path d="M10 2 C18 12 18 28 10 38 C2 28 2 12 10 2 Z" fill="var(--pg-body, #6f83a3)" /></svg>
				</div>
			{/each}

			{#if season === 'christmas' && !raining}
				<div class="snow">
					<svg viewBox="0 0 1920 1620">
						<path d={SNOW} fill="#fff" opacity="0.8" />
					</svg>
				</div>
			{/if}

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
	.cast {
		position: absolute;
		left: 0;
	}
	.cast :global(.gaston) {
		display: block;
		width: 150px;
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
	@keyframes peck {
		30%,
		60% {
			transform: rotate(16deg) translateY(10px);
		}
	}
	.arc-light {
		animation: arc-glint 5.1s ease-in-out infinite;
	}
	@keyframes arc-glint {
		0%,
		100% {
			opacity: 0.15;
		}
		50% {
			opacity: 0.85;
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

	.snow {
		position: absolute;
		left: 0;
		top: -540px;
		width: 1920px;
		height: 1620px;
		animation: snow 18s linear infinite;
	}
	.snow svg {
		width: 100%;
		height: 100%;
		display: block;
	}
	@keyframes snow {
		from {
			transform: translate(0, 0);
		}
		to {
			transform: translate(-40px, 540px);
		}
	}
	.plane {
		display: block;
		width: 54px;
	}
	.plane-light {
		animation: plane-blink 1.6s steps(1) infinite;
	}
	@keyframes plane-blink {
		0% {
			opacity: 1;
		}
		20% {
			opacity: 0;
		}
	}
	.shoot {
		position: absolute;
		width: 150px;
		height: 2.5px;
		border-radius: 2px;
		background: linear-gradient(to right, transparent, #fff);
		transform-origin: 0 50%;
		opacity: 0;
		animation: shoot 1.1s ease-out forwards;
	}
	@keyframes shoot {
		0% {
			opacity: 0;
			transform: rotate(24deg) translateX(0);
		}
		15% {
			opacity: 1;
		}
		100% {
			opacity: 0;
			transform: rotate(24deg) translateX(380px);
		}
	}
	.barge {
		display: block;
		width: 340px;
	}
	.bulb {
		animation: bulb 1.4s ease-in-out infinite;
	}
	@keyframes bulb {
		50% {
			opacity: 0.25;
		}
	}
	.cat {
		opacity: 0;
		animation: cat 16s ease-in-out forwards;
	}
	@keyframes cat {
		0% {
			opacity: 0;
			transform: translateX(0) scale(1, 1);
		}
		5%,
		28% {
			opacity: 1;
			transform: translateX(0) scale(1, 1);
		}
		38%,
		48% {
			opacity: 1;
			transform: translateX(0) scale(1.3, 0.8);
		}
		56% {
			opacity: 1;
			transform: translateX(0) scale(1, 1);
		}
		90% {
			opacity: 1;
			transform: translateX(var(--run)) scale(1, 1);
		}
		93%,
		100% {
			opacity: 0;
			transform: translateX(var(--run)) scale(1, 1);
		}
	}
	.cat {
		transform-box: fill-box;
		transform-origin: 0 100%;
	}
	.flicker {
		animation: flicker 1.1s linear 1;
	}
	@keyframes flicker {
		0%,
		100% {
			opacity: 1;
		}
		10% {
			opacity: 0.25;
		}
		20% {
			opacity: 1;
		}
		35% {
			opacity: 0.1;
		}
		45% {
			opacity: 0.9;
		}
		60% {
			opacity: 0.2;
		}
		72% {
			opacity: 1;
		}
		85% {
			opacity: 0.4;
		}
	}
	.burst {
		opacity: 0;
		transform-origin: 0 0;
		animation: burst 2.8s cubic-bezier(0.1, 0.7, 0.3, 1) both;
	}
	@keyframes burst {
		0% {
			opacity: 1;
			transform: scale(0.04);
		}
		55% {
			opacity: 1;
			transform: scale(calc(var(--s) * 0.92));
		}
		100% {
			opacity: 0;
			transform: scale(var(--s)) translateY(14px);
		}
	}
	.shoo {
		transition:
			transform 2.6s cubic-bezier(0.2, 0.7, 0.3, 1),
			opacity 1.4s ease-out;
	}
	.shoo--off {
		opacity: 0;
		transition:
			transform 1.9s cubic-bezier(0.5, 0, 0.9, 0.6),
			opacity 1.9s ease-in;
	}
	.shoo--l.shoo--off {
		transform: translate(-760px, -640px) rotate(-14deg) scale(0.5);
	}
	.shoo--r.shoo--off {
		transform: translate(680px, -700px) rotate(12deg) scale(0.5);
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
