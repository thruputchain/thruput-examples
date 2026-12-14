#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 1 ]]; then echo "usage: build.sh OUTPUT-DIRECTORY" >&2; exit 2; fi
src=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$src/../../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
export RUSTUP_TOOLCHAIN=nightly-2026-07-01
llvm=${LLVM_BIN:-$(dirname "$(command -v llc)")}
# Check the compiler tools before building the Rust dependencies.
for tool in llc opt; do
    version=$("$llvm/$tool" --version)
    if [[ $version != *"LLVM version 23."* ]]; then
        echo "Expected LLVM 23 for $tool. Set LLVM_BIN to its bin directory." >&2
        exit 1
    fi
done

mkdir -p "$out/verifier" "$out/guest/.cargo"
cp -R "$src/verifier/." "$out/verifier/"
cp -R "$src/guest/." "$out/guest/"
cd "$out/verifier"
cargo metadata --locked --format-version 1 > "$out/metadata.json"
# Apply the RV32 squaring change to the pinned source in this build only.
python3 - "$out" <<'PYTHON'
import json, shutil, sys
from pathlib import Path
out = Path(sys.argv[1])
packages = json.loads((out / 'metadata.json').read_text())['packages']
source = next(Path(p['manifest_path']).parent for p in packages if p['name'] == 'twenty-first' and p['version'] == '3.2.0')
shutil.copytree(source, out / 'twenty-first', dirs_exist_ok=True)
with Path('Cargo.toml').open('a') as manifest:
    manifest.write('\n[patch.crates-io]\ntwenty-first = { path = "../twenty-first" }\n')
PYTHON
(cd "$out/twenty-first" && patch -p1 < "$src/verifier/sbox.patch")
cargo update --offline -p twenty-first --precise 3.2.0
RUSTFLAGS='--cfg getrandom_backend="wasm_js"' CARGO_TARGET_DIR="$out/wasm-build" cargo rustc --release --locked --target wasm32-unknown-unknown -- --emit=llvm-ir
"$llvm/opt" -S -passes='internalize,globaldce,strip-dead-prototypes' -internalize-public-api-list=verify_payment,proof_ptr "$out/wasm-build/wasm32-unknown-unknown/release/deps/hash_payment_verifier.ll" -o "$out/only.ll"
python3 "$src/verifier/retarget.py" "$out/only.ll" "$out/rv.ll"
"$llvm/opt" -strip-debug -passes='function(lower-atomic),default<O2>' "$out/rv.ll" -o "$out/rv.bc"
"$llvm/llc" -mtriple=riscv32-unknown-none-elf -mcpu=generic-rv32 -mattr=+m,+unaligned-scalar-mem,+relax -O=2 -function-sections -data-sections -filetype=obj "$out/rv.bc" -o "$out/guest/verifier.o"

cd "$out/guest"
cp "$repo/.cargo/"{config,contract}.toml .cargo/
cp "$repo/thruput.toml" .
cargo metadata --locked --format-version 1 > "$out/guest-metadata.json"
python3 - "$out/guest-metadata.json" <<'PYTHON'
import json, sys
from pathlib import Path
runtime = next(Path(p['manifest_path']).parent for p in json.loads(Path(sys.argv[1]).read_text())['packages'] if p['name'] == 'thruput-rv32-runtime')
script = (runtime / 'link/thruput-rv32.ld').read_text()
region = 'DATA (rw) : ORIGIN = 0, LENGTH = 1M'
assert script.count(region) == 1
Path('guest.ld').write_text(script.replace(region, region.replace('1M', '4608K')))
config = Path('.cargo/config.toml')
flags = config.read_text()
assert flags.count('-Tthruput-rv32.ld') == 1, "expected the SDK linker script in .cargo/config.toml"
config.write_text(flags.replace('-Tthruput-rv32.ld', '-T' + str(Path('guest.ld').resolve())))
PYTHON
CARGO_TARGET_DIR="$out/guest-build" thruput build --stack-size 128K -p hash-payment-contract
