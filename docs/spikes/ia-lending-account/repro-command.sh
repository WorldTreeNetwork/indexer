#!/bin/sh
# Re-check that archive.org will not borrow without the patron's own login,
# and that availability is public. No credentials. No production code.
set -eu
id=prideandprejudice00aust
base=https://archive.org/services/loans/loan/
ua='worldtree-spike/1.0'
for action in availability browse_book borrow_book; do
	echo "=== $action ==="
	curl -sS -m 25 -A "$ua" -w '\nHTTP %{http_code}\n' \
		"$base?action=$action&identifier=$id"
	echo
done
echo '=== media_url (no format) ==='
curl -sS -m 25 -A "$ua" -w '\nHTTP %{http_code}\n' \
	"$base?action=media_url&identifier=$id"
echo
echo '=== authentication_document (first 500 bytes) ==='
curl -sS -m 25 -A "$ua" -w '\nHTTP %{http_code}\n' \
	"$base?action=authentication_document&identifier=$id" | head -c 500
echo
