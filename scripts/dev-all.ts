/**
 * The website and a local catalog together: `bun run dev:all`.
 * Ctrl-C stops both.
 */
import { spawn } from 'node:child_process';

const procs = [
	spawn('bun', ['scripts/dev-catalog.ts', ...process.argv.slice(2)], { stdio: 'inherit' }),
	spawn('bun', ['run', 'dev'], { stdio: 'inherit' })
];
const stop = () => procs.forEach((p) => p.kill());
process.on('SIGINT', stop);
process.on('SIGTERM', stop);
for (const p of procs) p.on('close', stop);
