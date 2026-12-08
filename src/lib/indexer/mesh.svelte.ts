/**
 * A preview of the browser's place in the mesh. The figures are made up.
 * Nothing here connects to a peer or to `/mesh/v1`. The real mesh will wrap
 * mesh-core (wasm) over WebRTC, signal through that route, and fetch a
 * chunk from the server only when no peer holds it.
 */
import { MESH_IDLE } from './mock.ts';
import type { MeshStatus } from './types.ts';

export class MeshPeer {
	status = $state<MeshStatus>({ ...MESH_IDLE });
	#timer: ReturnType<typeof setInterval> | undefined;

	/** Start the made-up figures. This does not join a network. */
	preview() {
		if (this.status.state !== 'off') return;
		this.status = { ...MESH_IDLE, state: 'connecting' };
		setTimeout(() => {
			if (this.status.state !== 'connecting') return;
			this.status = { ...this.status, state: 'joined', peers: 3 };
			this.#timer = setInterval(() => this.#tick(), 900);
		}, 1200);
	}

	/** Stop the preview and clear the figures. */
	stop() {
		clearInterval(this.#timer);
		this.#timer = undefined;
		this.status = { ...MESH_IDLE };
	}

	#tick() {
		const chunk = 256 * 1024;
		const s = this.status;
		const fromPeer = Math.random() < 0.85;
		this.status = {
			...s,
			peers: Math.max(
				1,
				Math.min(12, s.peers + (Math.random() < 0.3 ? (Math.random() < 0.5 ? -1 : 1) : 0))
			),
			chunksHeld: s.chunksHeld + 1,
			bytesDown: s.bytesDown + chunk,
			bytesFromSeed: s.bytesFromSeed + (fromPeer ? 0 : chunk),
			bytesUp: s.bytesUp + (Math.random() < 0.7 ? chunk : 0)
		};
	}
}
