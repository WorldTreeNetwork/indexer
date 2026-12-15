import { chromium, expect } from '@playwright/test';
const base = process.env.UI_BASE;
const browser = await chromium.launch({ headless: true });
try {
	const context = await browser.newContext();
	await context.route('**/*', (route) =>
		new URL(route.request().url()).origin === base ? route.continue() : route.abort()
	);
	const page = await context.newPage();
	/** @type {import('@playwright/test').Response[]} */
	const responses = [];
	page.on('response', (r) => {
		if (r.url().includes('/catalog/v1/search')) responses.push(r);
	});
	const rows = page.locator('section[aria-label="Results"] ol > li');
	/** @param {string} s */
	async function visit(s) {
		await page.goto(base + '/search/?q=owl&per=10' + s);
		await expect(page.getByRole('heading', { level: 1 })).not.toContainText('Searching');
	}
	if (process.env.OUTAGE === '1') {
		await visit('&year=1979&language=en');
		await expect(page.getByRole('link', { name: 'Retry title search' })).toBeVisible();
		if (!responses.some((r) => r.status() === 503)) throw Error('No real proxied 503');
		await page.getByRole('link', { name: 'Retry title search' }).click();
		await expect(rows).toHaveCount(10);
		await page.waitForURL((u) => u.searchParams.get('mode') === 'title');
		const u = new URL(page.url());
		if (
			u.searchParams.get('mode') !== 'title' ||
			u.searchParams.has('year') ||
			u.searchParams.has('language')
		)
			throw Error('retry filters');
		console.log('PASS real 503 through Vite; explicit title retry returned signed records');
	} else {
		await visit('');
		await expect(rows).toHaveCount(10);
		await expect(rows.first()).toContainText('Archive metadata · unsigned');
		await expect(rows.first()).toContainText('Alice');
		await expect(rows.first()).toContainText('title');
		const first = await rows
			.locator('a[href*="id=edition-"]')
			.evaluateAll((es) => [...new Set(es.map((e) => e.getAttribute('href')))]);
		if (first.length !== 10) throw Error('missing signed edition links');
		for (const href of first)
			if (!/id=edition-\d+/.test(href)) throw Error('unsigned item identity');
		const magnet = await rows.first().locator('a[href^="magnet:"]').getAttribute('href');
		const id = Number(new URL(first[0], base).searchParams.get('id').split('-')[1]);
		if (!magnet.toLowerCase().includes('btih:' + (id + 1).toString(16).padStart(2, '0').repeat(20)))
			throw Error('magnet does not bind signed fixture hash');
		await page.getByRole('link', { name: 'Next ›' }).click();
		await page.waitForURL((u) => u.searchParams.get('page') === '2');
		await expect(page.locator('ol')).toHaveAttribute('start', '11');
		await expect(rows).toHaveCount(10);
		if (!new URL(page.url()).searchParams.get('identity')) throw Error('missing page identity');
		const second = await rows
			.locator('a[href*="id=edition-"]')
			.evaluateAll((es) => [...new Set(es.map((e) => e.getAttribute('href')))]);
		if (second.some((x) => first.includes(x))) throw Error('page overlap');
		/** @param {string} year @param {string} lang @param {number} total */
		async function filter(year, lang, total) {
			await page.getByLabel('Year or range', { exact: true }).fill(year);
			await page.getByLabel('Language codes', { exact: true }).fill(lang);
			await page.getByRole('button', { name: 'Apply filters' }).click();
			await page.waitForURL(
				(u) =>
					(u.searchParams.get('year') || '') === year &&
					(u.searchParams.get('language') || '') === lang
			);
			await expect(page.getByRole('heading', { level: 1 })).not.toContainText('Searching');
			await expect(page.getByRole('heading', { level: 1 })).toContainText(`${total} results`);
			const u = new URL(page.url());
			if (u.searchParams.has('identity') || u.searchParams.has('page'))
				throw Error('filter failed paging reset');
		}
		await filter('', 'en', 20);
		await filter('1979', '', 20);
		await filter('1979', 'en', 10);
		await expect(rows).toHaveCount(10);
		await expect(rows.first()).toContainText('1979');
		await filter('', '', 40);
		if (
			new URL(page.url()).searchParams.has('year') ||
			new URL(page.url()).searchParams.has('language')
		)
			throw Error('empty reset');
		await visit('&page=2&identity=stale');
		await expect(
			page.getByRole('status').filter({ hasText: 'Restarted from the first page' })
		).toBeVisible();
		if (new URL(page.url()).searchParams.has('page')) throw Error('stale identity not reset');
		if (responses.length < 7 || responses.some((r) => r.status() !== 200))
			throw Error('API response failure');
		console.log(
			'PASS real library API: explanations, signed links, disjoint page 2, individual/combined filters, blank reset, stale identity restart; requests=' +
				responses.length
		);
	}
} finally {
	await browser.close();
}
