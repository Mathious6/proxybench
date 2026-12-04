#!/bin/sh
set -eu

js_minor() {
	sed -n "s/^    \"@tauri-apps\/$1\": \[\"@tauri-apps\/$1@\([0-9]*\.[0-9]*\)\..*/\1/p" bun.lock | head -n 1
}

rust_minor() {
	awk -v crate="$1" '$0 == "name = \"" crate "\"" { getline; split($3, v, "\""); split(v[2], p, "."); print p[1] "." p[2]; exit }' src-tauri/Cargo.lock
}

failed=0
check() {
	js=$(js_minor "$1")
	rust=$(rust_minor "$2")
	if [ -z "$js" ] || [ -z "$rust" ]; then
		echo "Missing @tauri-apps/$1 or $2 in the lockfiles."
		failed=1
	elif [ "$js" != "$rust" ]; then
		echo "@tauri-apps/$1 is $js but $2 is $rust."
		failed=1
	else
		echo "@tauri-apps/$1 and $2 are both $js."
	fi
}

check api tauri
for plugin in $(sed -n 's/^    "@tauri-apps\/plugin-\([a-z-]*\)": \[.*/\1/p' bun.lock); do
	check "plugin-$plugin" "tauri-plugin-$plugin"
done
exit "$failed"
