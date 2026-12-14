"""Adapt the pinned single-threaded verifier IR to the RV32 contract."""
from pathlib import Path
import re
import sys

# These imports came from web-time / wasm-bindgen. They supply a fixed timestamp
# to upstream profiling. No entropy, transcript or verification callback is allowed.
CLOCK = {
    "__wbindgen_externref_statics_end": 1,
    "__wbindgen_object_drop_ref": None,
    "__wbindgen_object_clone_ref": 1,
    "__wbg_static_accessor_GLOBAL_e4293fb22cbe77da": 1,
    "__wbg_static_accessor_GLOBAL_THIS_003ee833af9699fc": 1,
    "__wbg_static_accessor_WINDOW_b5e0810bfecb7feb": 1,
    "__wbg_static_accessor_SELF_53bb20457401453d": 1,
    "__wbg___wbindgen_is_undefined_be5b34249ff1fc15": 0,
    "__wbg_now_e7c6795a7f81e10f": 0.0,
    "__wbg_performance_7e4e4494fdc9d07a": 1,
}
ir = Path(sys.argv[1]).read_text()
assert 'target triple = "wasm32-unknown-unknown"' in ir
ir = re.sub(r'target datalayout = ".*"', 'target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"', ir)
ir = ir.replace('target triple = "wasm32-unknown-unknown"', 'target triple = "riscv32-unknown-none-elf"')
ir = ir.replace('"target-cpu"="generic"', '"target-cpu"="generic-rv32"')
assert set(re.findall(r'@llvm\.wasm\.([\w.]+)', ir)) == {'memory.grow.i32'}
ir = ir.replace('@llvm.wasm.memory.grow.i32', '@pq_grow')
ir = re.sub(r'^declare i32 @pq_grow.*$', 'declare i32 @pq_grow(i32, i32)', ir, flags=re.M)
# dlmalloc starts without a preexisting chunk and obtains pages from pq_grow.
ir = ir.replace('@__heap_end = external dso_local global i8', '').replace('@__heap_end', '@__heap_base')

imports = dict(re.findall(r'^attributes #(\d+) = [^\n]*?"wasm-import-name"="([^"]+)"', ir, re.M))
seen = set()
def clock_stub(match):
    line = match[0]
    attr = re.search(r'#(\d+)$', line)
    if not attr or attr[1] not in imports:
        return line
    method = imports[attr[1]]
    result = CLOCK[method]  # fail closed on any unrecognized host callback
    seen.add(method)
    sig = re.search(r'(i32|double|void) @([^\(]+)\(([^)]*)\)', line)
    result_type, name, args = sig.groups()
    args = ', '.join('i32 %a' + str(i) for i, _ in enumerate(re.findall(r'\bi32\b', args)))
    ret = result_type if result is None else f'{result_type} {result}'
    return f'define internal {result_type} @{name}({args}) {{ ret {ret} }}'

ir = re.sub(r'^declare [^\n]+$', clock_stub, ir, flags=re.M)
assert seen == set(CLOCK)
ir = re.sub(r'^!llvm.module.flags = .*', '', ir, flags=re.M)
Path(sys.argv[2]).write_text(ir)
