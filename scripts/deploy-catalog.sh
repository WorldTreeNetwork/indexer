#!/usr/bin/env bash
# Deploy the catalog backend (index-server, optionally index-crawler) into the
# catalog VM behind https://catalog.worldtree.network.
#
#   scripts/deploy-catalog.sh                 # build + swap index-server, restart, verify
#   scripts/deploy-catalog.sh --crawler       # also swap index-crawler (a running crawl is not touched)
#   scripts/deploy-catalog.sh --units         # also install deploy/catalog/vm/* and the gateway route
#   scripts/deploy-catalog.sh --rollback      # put the previous index-server back
#
# The VM's root filesystem is a btrfs subvolume on the Mjolnir host
# (@vms/<id>), so binaries are installed from the host side and the service
# is restarted inside the guest with `mj exec`. Runbook: deploy/catalog/README.md.
set -euo pipefail

HOST=${CATALOG_HOST:-root@45.76.77.97}
VM=${CATALOG_VM:-L8fUCdVsECbp8MKoeFvMXw}
PROFILE=${MJOLNIR_PROFILE:-cloud}
URL=${CATALOG_URL:-https://catalog.worldtree.network}
ROOT=/var/lib/mjolnir/btrfs/@vms/$VM
BIN=$ROOT/usr/local/bin
# Debian bookworm's glibc (2.36) is older than the guest's Ubuntu 24.04 (2.39).
IMAGE=${CATALOG_BUILD_IMAGE:-rust:1.95.0-bookworm}
TARGET_DIR=target/linux-bookworm

crawler=0 units=0 rollback=0
for a in "$@"; do
	case $a in
	--crawler) crawler=1 ;;
	--units) units=1 ;;
	--rollback) rollback=1 ;;
	*) echo "unknown option $a" >&2; exit 2 ;;
	esac
done

cd "$(dirname "$0")/.."

guest() { mj exec --profile "$PROFILE" "$VM" "$1"; }

health() {
	for _ in $(seq 1 30); do
		if curl -fsS -m 5 "$URL/healthz" >/dev/null 2>&1 &&
			curl -fsS -m 5 -o /dev/null "$URL$1"; then
			return 0
		fi
		sleep 2
	done
	return 1
}

if ((rollback)); then
	ssh "$HOST" "set -e; test -x $BIN/index-server.prev
		mv $BIN/index-server $BIN/index-server.failed
		mv $BIN/index-server.prev $BIN/index-server"
	guest 'systemctl restart catalog'
	health /healthz && echo "› rolled back; $URL is healthy"
	exit 0
fi

pkgs=(-p index-server)
((crawler)) && pkgs+=(-p index-crawler)

echo "› building ${pkgs[*]} in $IMAGE"
mkdir -p .dev/cargo-linux
docker run --rm -u "$(id -u):$(id -g)" \
	-e CARGO_HOME=/cargo -e RUSTUP_HOME=/usr/local/rustup \
	-v "$PWD":/src -v "$PWD/.dev/cargo-linux":/cargo -w /src "$IMAGE" \
	cargo build --release --locked "${pkgs[@]}" --target-dir "$TARGET_DIR"

out=$TARGET_DIR/release
echo "› uploading into VM $VM"
scp -q "$out/index-server" "$HOST:$BIN/index-server.new"
((crawler)) && scp -q "$out/index-crawler" "$HOST:$BIN/index-crawler.new"
if ((units)); then
	scp -q deploy/catalog/vm/catalog.service deploy/catalog/vm/catalog-crawl.service "$HOST:$ROOT/etc/systemd/system/"
	scp -q deploy/catalog/gateway-catalog.toml "$HOST:/etc/mjolnir/gateway.d/catalog.toml"
fi

ssh "$HOST" "set -e
	chmod 755 $BIN/index-server.new
	cp -p $BIN/index-server $BIN/index-server.prev
	mv $BIN/index-server.new $BIN/index-server
	if [ -f $BIN/index-crawler.new ]; then
		chmod 755 $BIN/index-crawler.new
		cp -p $BIN/index-crawler $BIN/index-crawler.prev
		mv $BIN/index-crawler.new $BIN/index-crawler
	fi
	if [ $units = 1 ]; then systemctl reload mjolnir-gateway; fi
	sha256sum $BIN/index-server"

echo "› restarting catalog in the VM"
guest 'systemctl daemon-reload; systemctl restart catalog'

echo "› verifying $URL"
if health "/v1/search?q=popeye&limit=1"; then
	echo "› healthy: $(curl -fsS -m 5 "$URL/healthz")"
else
	echo "› health check failed; rolling back" >&2
	guest 'journalctl -u catalog --no-pager -n 20' || true
	ssh "$HOST" "mv $BIN/index-server.prev $BIN/index-server"
	guest 'systemctl restart catalog'
	exit 1
fi
