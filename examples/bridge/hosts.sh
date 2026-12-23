#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
bash run.sh
cd generated
cc -std=c11 -O2 -Wall -Werror -fPIC -shared -I"$NODE_INCLUDE" node/addon.c \
    -L. -lba_bridge -Wl,-rpath,'$ORIGIN/..' -lm -o node/bridge.node
node <<'JS'
const b = require('./node'), a = require('node:assert/strict')
a.equal(b.add(3, -1), 2)
for (const x of [1.2, 2**31, NaN, "3"]) a.throws(()=>b.add(x, 0))
const dst = Buffer.alloc(3)
a.equal(b.copy_bytes(Buffer.from("abcd"), dst), 3n)
a.equal(dst.toString(), 'abc')
a.equal(b.copy_bytes(Buffer.alloc(0), dst), 0n)
a.throws(()=>b.copy_bytes(dst, dst.subarray(1)))
JS
cat >bindings_test.go <<'GO'
package bloodbridge
import "testing"
func TestNative(t *testing.T) {
    if v,e:=Add(3,-1); v!=2 || e!=nil { t.Fatal(v,e) }
    dst:=make([]byte,3)
    if n,e:=Copy_bytes([]byte("abcd"),dst); n!=3 || e!=nil || string(dst)!="abc" { t.Fatal(n,e,dst) }
    if n,e:=Copy_bytes(nil,dst); n!=0 || e!=nil { t.Fatal(n,e) }
    if _,e:=Copy_bytes(dst,dst[1:]); e==nil { t.Fatal("overlap") }
}
GO
GO111MODULE=off CGO_ENABLED=1 go test -v .
echo "PASS Node.js and Go"
