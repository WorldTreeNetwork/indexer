import { getContext, setContext } from 'svelte';
import { MeshPeer } from './mesh.svelte.ts';

const KEY = Symbol('mesh-peer');

/** One mesh peer per tab, created by the root layout. */
export function provideMesh(): MeshPeer {
	return setContext(KEY, new MeshPeer());
}

export function useMesh(): MeshPeer {
	return getContext<MeshPeer>(KEY);
}
