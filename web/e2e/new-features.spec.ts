import type { Locator, Page } from '@playwright/test';
import { ADMIN, expect, expectNoHorizontalOverflow, test } from './fixtures';

/**
 * Journeys of the newer features, run after `journeys.spec.ts` on the same
 * instance (file names are ordered): the browser scenario editor, the Telegraf
 * ingestion tokens, the template import and the right-to-left interface.
 * Each one is independent of the others; only the signed-in administrator is shared.
 */
test.describe.configure({ mode: 'serial' });

/**
 * The last journey signs out, which ends the session kept by the first one: sign in
 * again (or create the account when the first journeys did not run).
 */
test('0. an administrator session is available', async ({ page, context, env }) => {
	await page.goto('/');
	await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
	if (/\/setup$/.test(page.url())) {
		await page.getByLabel('Setup code', { exact: true }).fill(env.setupCode);
		await page.getByLabel('Username', { exact: true }).fill(ADMIN.username);
		await page.getByLabel('Password', { exact: true }).fill(ADMIN.password);
		await page.getByLabel('Confirm password', { exact: true }).fill(ADMIN.password);
		await page.getByRole('button', { name: 'Create account and continue' }).click();
		await expect(page).toHaveURL(/\/welcome/);
	} else if (await page.getByRole('button', { name: 'Sign in', exact: true }).isVisible()) {
		await page.getByRole('textbox', { name: 'Username', exact: true }).fill(ADMIN.username);
		await page.getByLabel('Password', { exact: true }).fill(ADMIN.password);
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page.locator('main#main')).toBeVisible();
		await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toHaveCount(0);
	}
	env.storageState = await context.storageState();
});

/** One row of the step editor, found by the label of its action selector. */
function stepRow(page: Page, number: number): Locator {
	return page.getByRole('listitem').filter({ has: page.getByLabel(`Action of step ${number}`, { exact: true }) });
}

test('1. browser scenario: edit the steps, validation, sidecar unavailable', async ({ page, env }) => {
	await page.goto('/targets/new?kind=browser');
	await expect(page.getByRole('button', { name: 'Add a step' })).toBeVisible();
	await expect(page.getByText('No step yet. Start with a step that opens a page.')).toBeVisible();
	const submit = page.getByRole('button', { name: 'Add monitor', exact: true });
	await expect(submit).toBeDisabled();
	await expectNoHorizontalOverflow(page);

	await page.getByRole('textbox', { name: 'Name', exact: true }).fill('E2E browser scenario');
	await page.getByRole('textbox', { name: 'Address', exact: true }).first().fill(env.targetUrl());

	// The first step is a page to open, and its address is required.
	await page.getByRole('button', { name: 'Add a step' }).click();
	await expect(page.getByLabel('Action of step 1', { exact: true })).toHaveValue('goto');
	await expect(stepRow(page, 1).getByText('Address is required.')).toBeVisible();
	await expect(submit).toBeDisabled();
	await stepRow(page, 1).getByRole('textbox', { name: 'Address', exact: true }).fill('/login');
	await expect(page.getByText('Address is required.')).toHaveCount(0);
	await expect(submit).toBeEnabled();

	// A second step: a click needs a selector.
	await page.getByRole('button', { name: 'Add a step' }).click();
	await expect(page.getByLabel('Action of step 2', { exact: true })).toHaveValue('click');
	await expect(stepRow(page, 2).getByText('Selector is required.')).toBeVisible();
	await expect(submit).toBeDisabled();
	await stepRow(page, 2).getByRole('textbox', { name: 'Selector', exact: true }).fill('text=Sign in');
	await expect(page.getByText('Selector is required.')).toHaveCount(0);
	await expect(submit).toBeEnabled();
	await expectNoHorizontalOverflow(page);

	// Reorder: a scenario must start with a page to open.
	await page.getByRole('button', { name: 'Move step 2 up' }).click();
	await expect(page.getByLabel('Action of step 1', { exact: true })).toHaveValue('click');
	await expect(page.getByText('The first step must open a page.')).toBeVisible();
	await expect(submit).toBeDisabled();
	await page.getByRole('button', { name: 'Move step 1 down' }).click();
	await expect(page.getByLabel('Action of step 1', { exact: true })).toHaveValue('goto');
	await expect(page.getByText('The first step must open a page.')).toHaveCount(0);
	await expect(stepRow(page, 2).getByRole('textbox', { name: 'Selector', exact: true })).toHaveValue('text=Sign in');

	// Delete: a third, empty step comes and goes.
	await page.getByRole('button', { name: 'Add a step' }).click();
	await expect(page.getByLabel('Action of step 3', { exact: true })).toBeVisible();
	await expect(submit).toBeDisabled();
	await page.getByRole('button', { name: 'Remove step 3' }).click();
	await expect(page.getByLabel('Action of step 3', { exact: true })).toHaveCount(0);
	await expect(submit).toBeEnabled();

	// Playing the scenario without the sidecar says so, in words, and does not crash.
	await page.getByRole('button', { name: 'Run now' }).click();
	await expect(page.getByText(/browser sidecar unavailable/i)).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText('The scenario cannot run')).toBeVisible();
	await expectNoHorizontalOverflow(page);

	// The scenario itself is valid: it can be saved.
	await submit.click();
	await expect(page).toHaveURL(/\/targets\/\d+$/);
	await expect(page.getByRole('heading', { level: 1, name: 'E2E browser scenario' })).toBeVisible();
	await expectNoHorizontalOverflow(page);
});

test('2. Telegraf: create an ingestion token, see it once, revoke it', async ({ page }) => {
	await page.goto('/settings/monitoring');
	const section = page.locator('#telegraf');
	await expect(section.getByRole('heading', { name: 'Telegraf', exact: true })).toBeVisible();
	await expect(section.getByText('No ingestion token yet.')).toBeVisible();
	await expectNoHorizontalOverflow(page);

	await section.getByRole('textbox', { name: 'Token name' }).fill('e2e-telegraf');
	await section.getByRole('button', { name: 'Create a token' }).click();
	await expect(section.getByText('Copy this token now: it will not be shown again.')).toBeVisible();
	const token = section.getByRole('listitem').filter({ hasText: 'e2e-telegraf' });
	await expect(token).toHaveCount(1);
	await expect(token).toContainText('…');
	await expectNoHorizontalOverflow(page);

	// Shown once: after a reload the token is listed, its secret is not.
	await page.reload();
	await expect(section.getByText('Copy this token now: it will not be shown again.')).toHaveCount(0);
	await expect(token).toHaveCount(1);

	// Revoking asks for a second click.
	await token.getByRole('button', { name: 'Revoke', exact: true }).click();
	await token.getByRole('button', { name: 'Revoke this token' }).click();
	await expect(section.getByText('No ingestion token yet.')).toBeVisible();
	await expect(section.getByRole('listitem').filter({ hasText: 'e2e-telegraf' })).toHaveCount(0);
	await expectNoHorizontalOverflow(page);
});

const LIBRENMS_OS = `os: acmeos
text: 'Acme Power Unit'
type: power
group: acme
over:
  - { graph: device_current, text: Current }
discovery:
  - sysObjectId:
      - .1.3.6.1.4.1.99999.1.
  - sysDescr:
      - Acme PU
`;

const LIBRENMS_DISCOVERY = `mib: ACME-MIB
modules:
  os:
    hardware: ACME-MIB::acmeModel.0
  sensors:
    temperature:
      data:
        - oid: acmeTempTable
          value: acmeTempValue
          num_oid: '.1.3.6.1.4.1.99999.2.1.3.{{ $index }}'
          descr: 'Probe {{ $acmeTempName }}'
          index: '{{ $index }}'
          divisor: 10
          high_limit: 60
        - oid: acmeAmbient.0
          num_oid: '.1.3.6.1.4.1.99999.3.1.0'
          descr: Ambient
    fanspeed:
      data:
        - oid: acmeFan
          descr: Fan
  mempools:
    data:
      - percent_used: .1.3.6.1.4.1.99999.5.1.0
        descr: Memory
        warn_percent: 85
`;

test('3. template import: preview a LibreNMS OS and discovery pair, then install', async ({ page }) => {
	await page.goto('/settings/monitoring');
	await page.getByRole('button', { name: 'Import a template', expanded: false }).click();
	await expectNoHorizontalOverflow(page);

	await page.locator('#tplimport-file').setInputFiles([
		{ name: 'acmeos.yaml', mimeType: 'text/yaml', buffer: Buffer.from(LIBRENMS_OS) },
		{ name: 'acme-discovery.yaml', mimeType: 'text/yaml', buffer: Buffer.from(LIBRENMS_DISCOVERY) }
	]);
	await page.getByRole('button', { name: 'Preview conversion' }).click();

	const result = page.locator('section[aria-labelledby="tplimport-result"]');
	await expect(result).toBeVisible();
	await expect(result.getByText('acme-power-unit', { exact: true })).toBeVisible();
	// What was taken, what was approximated, what was ignored.
	await expect(result.getByRole('radio', { name: /^Converted \([1-9]\d*\)$/ })).toBeAttached();
	await expect(result.getByRole('radio', { name: /^Partly converted \([1-9]\d*\)$/ })).toBeAttached();
	await expect(result.getByRole('radio', { name: /^Ignored \([1-9]\d*\)$/ })).toBeAttached();
	await expectNoHorizontalOverflow(page);

	// Ignored is the filter shown first: the fan has no numeric OID.
	await expect(result.getByText('numeric OID').first()).toBeVisible();
	await result.locator('label').filter({ hasText: /Partly converted \(/ }).click();
	await expect(result.getByText('label template').first()).toBeVisible();
	await result.locator('label').filter({ hasText: /^\s*Converted \(/ }).click();
	await expect(result.getByText('mempool: Memory')).toBeVisible();
	await expectNoHorizontalOverflow(page);

	await result.getByRole('button', { name: 'Install pack' }).click();
	await expect(result.getByText('is installed as the pack acme-power-unit.')).toBeVisible();
	await expectNoHorizontalOverflow(page);
});

test('4. Arabic switches the page to right to left and back', async ({ page }) => {
	await page.goto('/settings/account');
	const html = page.locator('html');
	await expect(html).toHaveAttribute('dir', 'ltr');

	await page.locator('#settings-language').selectOption('ar');
	await expect(html).toHaveAttribute('dir', 'rtl');
	await expect(html).toHaveAttribute('lang', 'ar');
	await expect(page.locator('main#main')).toBeVisible();

	// The main navigation of the shown layout (rail on a desktop, bar on a phone) fits the
	// screen. Its scrollWidth is not a measure of that: the folded rail keeps the name of each
	// destination as a hidden tooltip beside its icon, overflowing on purpose (in both
	// directions), so the check bears on the navigation box and on each of its controls.
	const viewport = page.viewportSize()!.width;
	for (const path of ['/settings/account', '/targets']) {
		await page.goto(path);
		await expect(html).toHaveAttribute('dir', 'rtl');
		const nav = page.getByRole('navigation', { name: 'الرئيسية', exact: true }).locator('visible=true');
		await expect(nav).toHaveCount(1);
		const layout = await nav.evaluate((node) => {
			const box = node.getBoundingClientRect();
			const style = getComputedStyle(node);
			return {
				scrolls: /auto|scroll/.test(style.overflowX) && node.scrollWidth > node.clientWidth,
				left: box.left,
				right: box.right,
				controls: [...node.querySelectorAll('a, button')]
					.map((control) => control.getBoundingClientRect())
					.filter((rect) => rect.width > 0)
					.map((rect) => ({ left: rect.left, right: rect.right }))
			};
		});
		expect(layout.scrolls, 'navigation scrolls sideways').toBe(false);
		expect(layout.left, 'navigation starts inside the screen').toBeGreaterThanOrEqual(-1);
		expect(layout.right, 'navigation ends inside the screen').toBeLessThanOrEqual(viewport + 1);
		expect(layout.controls.length, 'navigation has its links').toBeGreaterThan(0);
		for (const control of layout.controls) {
			expect(control.left, 'navigation link starts inside the navigation').toBeGreaterThanOrEqual(layout.left - 1);
			expect(control.right, 'navigation link ends inside the navigation').toBeLessThanOrEqual(layout.right + 1);
		}
		await expectNoHorizontalOverflow(page);
	}

	// And back to English.
	await page.goto('/settings/account');
	await page.locator('#settings-language').selectOption('en');
	await expect(html).toHaveAttribute('dir', 'ltr');
	await expect(html).toHaveAttribute('lang', 'en');
	await expect(page.locator('main#main')).toBeVisible();
	await expectNoHorizontalOverflow(page);
});
