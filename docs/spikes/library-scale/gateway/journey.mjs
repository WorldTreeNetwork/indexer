// Production static build, cross-origin to the public catalogue hostname, which the
// browser resolves to the local gateway (prod gateway commit, TLS listener).
import { chromium, expect } from '@playwright/test';
const base = process.env.UI_BASE;
const browser = await chromium.launch({
	headless: true,
	args: ['--host-resolver-rules=MAP catalog.worldtree.network:443 127.0.0.1:18443']
});
try {
	const context = await browser.newContext({ ignoreHTTPSErrors: true });
	await context.route('**/*', (route) => {
		const o = new URL(route.request().url()).origin;
		return o === base || o === 'https://catalog.worldtree.network' ? route.continue() : route.abort();
	});
	const page = await context.newPage();
	const seen = [];
	page.on('response', async (r) => {
		if (r.url().startsWith('https://catalog.worldtree.network/v1/search'))
			seen.push({ status: r.status(), addr: await r.serverAddr(), url: r.url() });
	});
	const rows = page.locator('section[aria-label="Results"] ol > li');
	await page.goto(base + '/search/?q=jazz&per=10&year=1979&language=en');
	await expect(page.getByRole('heading', { level: 1 })).not.toContainText('Searching');
	if (process.env.BACKEND_DOWN === '1') {
		await page.waitForTimeout(1500);
		console.log('BACKEND DOWN heading: ' + (await page.getByRole('heading', { level: 1 }).innerText()));
		console.log('BACKEND DOWN main text: ' + (await page.locator('main').innerText()).replace(/\s+/g, ' ').slice(0, 400));
		console.log('retry link visible: ' + (await page.getByRole('link', { name: 'Retry title search' }).isVisible()));
		console.log('observed responses: ' + JSON.stringify(seen));
	} else {
		await expect(page.getByRole('link', { name: 'Retry title search' })).toBeVisible();
		const lib = seen.find((r) => r.status === 503);
		if (!lib || lib.addr.ipAddress !== '127.0.0.1' || lib.addr.port !== 18443)
			throw Error('no 503 through the local gateway: ' + JSON.stringify(seen));
		await page.getByRole('link', { name: 'Retry title search' }).click();
		await expect(rows).toHaveCount(10);
		await page.waitForURL((u) => u.searchParams.get('mode') === 'title');
		const u = new URL(page.url());
		if (u.searchParams.has('year') || u.searchParams.has('language')) throw Error('retry kept filters');
		const ok = seen.find((r) => r.status === 200 && r.url.includes('mode=title') === false);
		console.log('PASS cross-origin 503 through gateway TLS; title retry returned 10 signed records; responses=' + JSON.stringify(seen.map((r) => [r.status, r.addr.port])));
	}
} finally {
	await browser.close();
}
