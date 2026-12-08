/**
 * Run a local catalog backend (index-server) for the website in dev.
 *
 * First run builds a synthetic signed catalogue in .dev/catalog with
 * `index-server fixture`; later runs reuse it. Then it serves that
 * directory on 127.0.0.1:8787, where Vite's /catalog proxy points.
 *
 *   bun run dev:catalog              # build (release) and serve
 *   CATALOG_RECORDS=50000 bun run dev:catalog --fresh
 *
 * --fresh deletes .dev/catalog first. The fixture's titles are synthetic
 * ("live concert radio #12"); point the site at the real catalog with
 * CATALOG_UPSTREAM=https://catalog.worldtree.network bun run dev.
 */
import { spawn } from 'node:child_process';
import { existsSync, rmSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';

const DATA = '.dev/catalog';
const KEY_FILE = '.dev/catalog.key';
const HTTP = process.env.CATALOG_HTTP ?? '127.0.0.1:8787';
const RECORDS = process.env.CATALOG_RECORDS ?? '20000';
const BIN = 'target/release/index-server';

function run(cmd: string[], capture = false): Promise<string> {
	return new Promise((ok, fail) => {
		const p = spawn(cmd[0], cmd.slice(1), {
			stdio: ['inherit', capture ? 'pipe' : 'inherit', 'inherit']
		});
		let out = '';
		p.stdout?.on('data', (b: Buffer) => (out += b.toString()));
		p.on('error', fail);
		p.on('close', (code) =>
			code === 0 ? ok(out) : fail(new Error(`${cmd.join(' ')} exited ${code}`))
		);
	});
}

if (process.argv.includes('--fresh')) rmSync('.dev', { recursive: true, force: true });

console.log('› building index-server (release)');
await run(['cargo', 'build', '--release', '-p', 'index-server']);

if (!existsSync(`${DATA}/manifest.ixsm`) || !existsSync(KEY_FILE)) {
	rmSync(DATA, { recursive: true, force: true });
	mkdirSync('.dev', { recursive: true });
	console.log(`› writing a synthetic catalogue of ${RECORDS} records to ${DATA}`);
	const key = (await run([BIN, 'fixture', '--out', DATA, '--records', RECORDS], true)).trim();
	writeFileSync(KEY_FILE, key + '\n');
}
const key = readFileSync(KEY_FILE, 'utf8').trim();

console.log(`› serving ${DATA} on http://${HTTP} (site reaches it at /catalog)`);
const server = spawn(
	BIN,
	['serve', '--data', DATA, '--publisher-key', key, '--http', HTTP, '--reload-secs', '0'],
	{ stdio: 'inherit' }
);
for (const sig of ['SIGINT', 'SIGTERM'] as const) process.on(sig, () => server.kill(sig));
server.on('close', (code) => process.exit(code ?? 0));
