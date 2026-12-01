<script lang="ts">
	/**
	 * Graphics cards the agent reads (`dumbmonit_gpu_*`): usage, video memory,
	 * temperature, power and clock, one row per card. Nothing is shown on a
	 * machine without a readable card — the agent then sends no series at all.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import { startPolling } from '#lib/poll.js';
	import { queryInstant, type Target } from '#lib/api/index.js';
	import { ErrorNotice, Panel, Plate } from '#lib/ui/index.js';
	import { formatBytes } from '../docker/api';

	interface Props {
		target: Target;
	}

	let { target }: Props = $props();

	interface GpuStat {
		id: string;
		name: string;
		usage: number | null;
		memUsed: number | null;
		memTotal: number | null;
		memPercent: number | null;
		temperature: number | null;
		power: number | null;
		frequency: number | null;
	}

	/** Same thresholds as the built-in rules "GPU temperature high" and "GPU memory full". */
	const HOT_CELSIUS = 90;
	const FULL_PERCENT = 95;

	let gpus = $state<GpuStat[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);

	function fold(series: { metric: Record<string, string>; values: [number, string][] }[]): GpuStat[] {
		const byId = new Map<string, GpuStat>();
		for (const serie of series) {
			const id = serie.metric.gpu ?? '';
			const value = Number(serie.values.at(-1)?.[1]);
			if (!id || !Number.isFinite(value)) continue;
			let gpu = byId.get(id);
			if (!gpu) {
				gpu = {
					id,
					name: serie.metric.name || id,
					usage: null,
					memUsed: null,
					memTotal: null,
					memPercent: null,
					temperature: null,
					power: null,
					frequency: null
				};
				byId.set(id, gpu);
			}
			const metric = serie.metric.__name__ ?? '';
			if (metric.endsWith('_utilization_percent')) gpu.usage = value;
			else if (metric.endsWith('_memory_used_bytes')) gpu.memUsed = value;
			else if (metric.endsWith('_memory_total_bytes')) gpu.memTotal = value;
			else if (metric.endsWith('_memory_used_percent')) gpu.memPercent = value;
			else if (metric.endsWith('_temperature_celsius')) gpu.temperature = value;
			else if (metric.endsWith('_power_watts')) gpu.power = value;
			else if (metric.endsWith('_frequency_mhz')) gpu.frequency = value;
		}
		return [...byId.values()].sort((a, b) => a.id.localeCompare(b.id, 'en'));
	}

	async function load(signal?: AbortSignal) {
		error = null;
		try {
			const series = await queryInstant(`{__name__=~"dumbmonit_gpu_.+", target="${target.id}"}`, signal);
			gpus = fold(series);
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === 'AbortError') return;
			error = cause;
			return false;
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		void target.id;
		loading = true;
		gpus = [];
		return startPolling(load, 60_000);
	});

	function hot(gpu: GpuStat): boolean {
		return gpu.temperature !== null && gpu.temperature > HOT_CELSIUS;
	}

	function full(gpu: GpuStat): boolean {
		return gpu.memPercent !== null && gpu.memPercent > FULL_PERCENT;
	}

	function memory(gpu: GpuStat): string {
		if (gpu.memUsed !== null && gpu.memTotal !== null) {
			return m.devices_gpu_memory_of({ used: formatBytes(gpu.memUsed), total: formatBytes(gpu.memTotal) });
		}
		if (gpu.memPercent !== null) return `${gpu.memPercent.toFixed(0)} %`;
		return '—';
	}

	const troubled = $derived(gpus.some((gpu) => hot(gpu) || full(gpu)));
</script>

{#if !loading && (error || gpus.length > 0)}
	<Panel title={m.devices_gpu_title()} description={m.devices_gpu_description()} padded={false} class="mt-6 rise-in">
		{#snippet aside()}
			{#if troubled}
				<Plate tone="warning" label={m.devices_gpu_attention()} />
			{/if}
		{/snippet}
		{#if error}
			<div class="px-5 py-4">
				<ErrorNotice {error} title={m.devices_gpu_err_title()} onretry={() => void load()} />
			</div>
		{:else}
			<ul class="divide-y divide-line">
				{#each gpus as gpu (gpu.id)}
					<li class="px-4 py-4 sm:px-5">
						<div class="flex flex-wrap items-center gap-x-3 gap-y-1">
							<p class="min-w-0 font-semibold text-ink break-words">{gpu.name}</p>
							<span class="font-mono text-xs text-ink-3">{gpu.id}</span>
							{#if hot(gpu)}
								<Plate tone="warning" label={m.devices_gpu_hot()} />
							{/if}
							{#if full(gpu)}
								<Plate tone="warning" label={m.devices_gpu_full()} />
							{/if}
						</div>
						<dl class="mt-2 grid grid-cols-2 gap-x-6 gap-y-2 text-sm sm:grid-cols-[auto_1fr_auto_1fr]">
							<dt class="text-ink-2">{m.devices_gpu_usage()}</dt>
							<dd class="tnum text-ink">{gpu.usage !== null ? `${gpu.usage.toFixed(0)} %` : '—'}</dd>
							<dt class="text-ink-2">{m.devices_gpu_memory()}</dt>
							<dd class="tnum text-ink">{memory(gpu)}</dd>
							<dt class="text-ink-2">{m.devices_gpu_temperature()}</dt>
							<dd class="tnum text-ink">{gpu.temperature !== null ? `${gpu.temperature.toFixed(0)} °C` : '—'}</dd>
							<dt class="text-ink-2">{m.devices_gpu_power()}</dt>
							<dd class="tnum text-ink">{gpu.power !== null ? `${gpu.power.toFixed(0)} W` : '—'}</dd>
							<dt class="text-ink-2">{m.devices_gpu_frequency()}</dt>
							<dd class="tnum text-ink">{gpu.frequency !== null ? `${gpu.frequency.toFixed(0)} MHz` : '—'}</dd>
						</dl>
					</li>
				{/each}
			</ul>
		{/if}
	</Panel>
{/if}
