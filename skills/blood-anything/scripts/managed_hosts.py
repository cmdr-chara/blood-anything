"""Generate JNI, Kotlin and P/Invoke clients for verified scalar and byte-slice ABIs."""

from textwrap import indent

from hosts import types

JAVA = {"8": "byte", "16": "short", "32": "int", "64": "long"}
CS = {"8": "sbyte", "16": "short", "32": "int", "64": "long"}


def java_type(ty):
    if ty.endswith("]"):
        return "byte[]"
    if ty.startswith("f"):
        return types(ty)[1]
    return JAVA[ty[1:]]


def kotlin_type(ty):
    return "ByteArray" if ty.endswith("]") else java_type(ty).capitalize()


def cs_type(ty):
    if ty.startswith("u"):
        return "byte" if ty == "u8" else "u" + CS[ty[1:]]
    return CS[ty[1:]] if ty.startswith("i") else java_type(ty)


def jni_type(ty):
    return "j" + java_type(ty).replace("[]", "Array")


def parameters(args, render):
    return ", ".join(f"{render(ty)} x{i}" for i, ty in enumerate(args))


def aliases(args):
    for i, ty in enumerate(args):
        for j, other in enumerate(args[:i]):
            if ty.endswith("]") and other.endswith("]") and "mut" in ty + other:
                yield i, j


def jni(name, args, result):
    symbol = ("ba_" + name).replace("_", "_1")
    fields = ", " + parameters(args, jni_type) if args else ""
    ret = jni_type(result)
    body = [f"{ret} value = 0;"]
    checks, acquire, release, call = [], [], [], []
    for i, ty in enumerate(args):
        if not ty.endswith("]"):
            call.append(f"({types(ty)[1]})x{i}")
            continue
        body.append(f"jbyte *p{i} = NULL, empty{i} = 0;")
        checks.append(f'if (!x{i}) {{ fail(env, "null byte array"); return 0; }}')
        acquire.extend(
            [
                f"jsize n{i} = (*env)->GetArrayLength(env, x{i});",
                f"if (n{i}) {{",
                f"    p{i} = (*env)->GetByteArrayElements(env, x{i}, NULL);",
                f"    if (!p{i}) goto cleanup;",
                "}",
            ]
        )
        call.extend([f"(uint8_t *)(p{i} ? p{i} : &empty{i})", f"(size_t)n{i}"])
        mode = "0" if ty.startswith("mut") else "JNI_ABORT"
        release.append(f"if (p{i}) (*env)->ReleaseByteArrayElements(env, x{i}, p{i}, {mode});")
    for i, j in aliases(args):
        checks.append(
            f'if ((*env)->IsSameObject(env, x{i}, x{j})) {{ fail(env, "aliased buffers"); return 0; }}'
        )
    body.extend(checks + acquire)
    body.extend(
        [
            'if (blood_thread_enter() != 0) { fail(env, "Blood entry"); goto cleanup; }',
            f"value = ({ret})ba_{name}({', '.join(call)});",
            "int trap = blood_last_trap_code();",
            "blood_thread_leave();",
            'if (trap) fail(env, "Blood trap");',
            "cleanup:",
            *release,
            "return value;",
        ]
    )
    return (
        f"JNIEXPORT {ret} JNICALL Java_BloodBridge_{symbol}(JNIEnv *env, jclass cls{fields}) {{\n"
        + indent("\n".join(body), "    ")
        + "\n}\n"
    )


def csharp(name, args, result):
    ret = cs_type(result)
    extern, call, body = [], [], []
    for i, ty in enumerate(args):
        x = f"x{i}"
        if ty.endswith("]"):
            direction = "[In, Out]" if ty.startswith("mut") else "[In]"
            extern.extend([f"{direction} byte[] {x}", f"UIntPtr n{i}"])
            body.append(f'if ({x} == null) throw new ArgumentNullException("{x}");')
            call.extend([f"{x}.Length == 0 ? new byte[1] : {x}", f"(UIntPtr){x}.Length"])
        else:
            extern.append(f"{cs_type(ty)} {x}")
            call.append(x)
    for i, j in aliases(args):
        body.append(
            f'if (ReferenceEquals(x{i}, x{j})) throw new ArgumentException("aliased buffers");'
        )
    body.extend(
        [
            'if (blood_thread_enter() != 0) throw new InvalidOperationException("Blood entry");',
            "try {",
            f"    {ret} value = Call_{name}({', '.join(call)});",
            "    int trap = blood_last_trap_code();",
            '    if (trap != 0) throw new InvalidOperationException("Blood trap " + trap);',
            "    return value;",
            "} finally { blood_thread_leave(); }",
        ]
    )
    return (
        f'[DllImport(Library, EntryPoint = "ba_{name}", CallingConvention = CallingConvention.Cdecl)]\n'
        f"private static extern {ret} Call_{name}({', '.join(extern)});\n"
        f"public static {ret} ba_{name}({parameters(args, cs_type)}) {{\n"
        + indent("\n".join(body), "    ")
        + "\n}"
    )


def managed(functions):
    java = ["public final class BloodBridge {", "    private BloodBridge() {}"]
    kotlin = ["object BloodBindings {"]
    native = ["""#include <jni.h>
#include "../bridge.h"

static void fail(JNIEnv *env, const char *message) {
    jclass error = (*env)->FindClass(env, "java/lang/IllegalArgumentException");
    if (error) (*env)->ThrowNew(env, error, message);
}
"""]
    cs = ["""using System;
using System.Runtime.InteropServices;

public static class BloodBridge {
#if BLOOD_MACOS
    private const string Library = "ba_bridge_shared";
#else
    private const string Library = "ba_bridge";
#endif"""]
    for method, ret in [("enter", "int"), ("leave", "void"), ("trap", "int")]:
        symbol = "blood_last_trap_code" if method == "trap" else "blood_thread_" + method
        cs.append(
            "    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]\n"
            f"    private static extern {ret} {symbol}();"
        )
    for name, fn in functions.items():
        args = list(fn["args"].values())
        ret = fn["result"]
        java.append(
            f"    public static native {java_type(ret)} ba_{name}({parameters(args, java_type)});"
        )
        params = ", ".join(f"x{i}: {kotlin_type(ty)}" for i, ty in enumerate(args))
        call = ", ".join(f"x{i}" for i in range(len(args)))
        kotlin.append(
            f"    fun ba_{name}({params}): {kotlin_type(ret)} = BloodBridge.ba_{name}({call})"
        )
        native.append(jni(name, args, ret))
        cs.append(indent(csharp(name, args, ret), "    "))
    return {
        "jvm/BloodBridge.java": "\n".join(java) + "\n}\n",
        "jvm/BloodBindings.kt": "\n".join(kotlin) + "\n}\n",
        "jvm/bridge.c": "\n".join(native),
        "BloodBridge.cs": "\n".join(cs) + "\n}\n",
    }
