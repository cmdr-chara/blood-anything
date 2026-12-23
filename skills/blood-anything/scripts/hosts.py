"""Generate synchronous Go and Node-API clients from a checked signature table."""


def types(t):
    if t.endswith("]"):
        return "[]byte", "uint8_t", "Buffer"
    if t.startswith("f"):
        return "float" + t[1:], ("float" if t == "f32" else "double"), "number"
    name = ("u" if t.startswith("u") else "") + "int" + t[1:]
    return name, name + "_t", "bigint" if t.endswith("64") else "number"


def go(functions):
    code = [
        """package bloodbridge

/*
#cgo LDFLAGS: $"""
        + """{SRCDIR}/libba_bridge.a -lm
#include "bridge.h"
*/
import "C"
import ("fmt"; "runtime")
"""
    ]
    if any(t.endswith("]") for f in functions.values() for t in f["args"].values()):
        code.append("""import "unsafe"

func ptr(x []byte) *C.uint8_t {
    if len(x)==0 { return new(C.uint8_t) }
    return (*C.uint8_t)(unsafe.Pointer(&x[0]))
}

func overlap(x,y []byte) bool {
    if len(x)==0 || len(y)==0 { return false }
    a,b := uintptr(unsafe.Pointer(&x[0])), uintptr(unsafe.Pointer(&y[0]))
    return a < b+uintptr(len(y)) && b < a+uintptr(len(x))
}
""")
    for name, f in functions.items():
        args, call, checks, slices = [], [], [], []
        for i, t in enumerate(f["args"].values()):
            x = f"x{i}"
            g, c, _ = types(t)
            args.append(x + " " + g)
            if t.endswith("]"):
                for y, ty in slices:
                    if "mut" in t + ty:
                        checks.append(
                            f'if overlap({x},{y}) {{ return 0,fmt.Errorf("overlapping buffers") }}'
                        )
                slices.append((x, t))
                call.extend([f"ptr({x})", f"C.size_t(len({x}))"])
            else:
                call.append(f"C.{c}({x})")
        ret = types(f["result"])[0]
        code.append(f"""
func {name.capitalize()}({", ".join(args)}) ({ret},error) {{
    {"; ".join(checks)}
    runtime.LockOSThread()
    defer runtime.UnlockOSThread()
    if s:=C.blood_thread_enter(); s!=0 {{ return 0,fmt.Errorf("Blood entry %d",s) }}
    defer C.blood_thread_leave()
    v:=C.ba_{name}({", ".join(call)})
    if s:=C.blood_last_trap_code(); s!=0 {{ return 0,fmt.Errorf("Blood trap %d",s) }}
    return {ret}(v),nil
}}
""")
    return "".join(code)


def node(functions):
    code = [
        """#include <node_api.h>
#include <math.h>
#include <float.h>
#include "../bridge.h"
#define CHECK(v) do { if (!(v)) { napi_throw_type_error(env,NULL,#v); return NULL; } } while(0)
"""
    ]
    exports, ts = [], []
    for name, f in functions.items():
        n = len(f["args"])
        code.append(f"""static napi_value js_{name}(napi_env env,napi_callback_info info) {{
    size_t argc={n + 1};
    napi_value args[{n + 1}], result;
    CHECK(napi_get_cb_info(env,info,&argc,args,NULL,NULL)==napi_ok && argc=={n});
""")
        call, slices, params = [], [], []
        for i, t in enumerate(f["args"].values()):
            x = f"x{i}"
            _, c, js = types(t)
            params.append(f"{x}: {js}")
            if js == "Buffer":
                code.append(f"""    void *{x}; size_t l{i}; bool ok{i}; uint8_t dummy{i};
    CHECK(napi_is_buffer(env,args[{i}],&ok{i})==napi_ok && ok{i});
    CHECK(napi_get_buffer_info(env,args[{i}],&{x},&l{i})==napi_ok);
    if (!l{i}) {x}=&dummy{i};
""")
                for j, ty in slices:
                    if "mut" in t + ty:
                        code.append(
                            f"    CHECK(!l{i} || !l{j} || (uintptr_t)x{i}+l{i}<=(uintptr_t)x{j} || (uintptr_t)x{j}+l{j}<=(uintptr_t)x{i});\n"
                        )
                slices.append((i, t))
                call.extend([x, f"l{i}"])
            elif js == "bigint":
                code.append(f"""    {c} {x}; bool lossless{i};
    CHECK(napi_get_value_bigint_{c[:-2]}(env,args[{i}],&{x},&lossless{i})==napi_ok && lossless{i});
""")
                call.append(x)
            else:
                code.append(
                    f"    double {x}; CHECK(napi_get_value_double(env,args[{i}],&{x})==napi_ok && isfinite({x}));\n"
                )
                if t == "f32":
                    code.append(f"    CHECK(fabs({x})<=FLT_MAX);\n")
                elif t != "f64":
                    macro = c[:-2].upper()
                    low = "0" if t.startswith("u") else macro + "_MIN"
                    code.append(f"    CHECK(trunc({x})=={x} && {x}>={low} && {x}<={macro}_MAX);\n")
                call.append(f"({c}){x}")
        _, c, js = types(f["result"])
        create = "bigint_" + c[:-2] if js == "bigint" else "double"
        code.append(f"""    CHECK(blood_thread_enter()==0);
    {c} value=ba_{name}({", ".join(call)});
    int trap=blood_last_trap_code();
    blood_thread_leave();
    if (trap) {{ napi_throw_error(env,NULL,"Blood trap"); return NULL; }}
    CHECK(napi_create_{create}(env,value,&result)==napi_ok);
    return result;
}}
""")
        exports.append(
            f'    CHECK(napi_create_function(env,"{name}",NAPI_AUTO_LENGTH,js_{name},NULL,&fn)==napi_ok && napi_set_named_property(env,exports,"{name}",fn)==napi_ok);'
        )
        ts.append(f"export function {name}({', '.join(params)}): {js};")
    code.append(
        "NAPI_MODULE_INIT() {\n    napi_value fn;\n"
        + "\n".join(exports)
        + "\n    return exports;\n}\n"
    )
    return "".join(code), "\n".join(ts) + "\n"


def extra(functions):
    addon, declarations = node(functions)
    return {
        "bindings.go": go(functions),
        "node/addon.c": addon,
        "node/index.d.ts": declarations,
        "node/index.js": "module.exports = require('./bridge.node')\n",
        "node/package.json": '{"type":"commonjs","main":"index.js","types":"index.d.ts"}\n',
    }
