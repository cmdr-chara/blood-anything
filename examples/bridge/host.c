#include "generated/bridge.h"
#include <assert.h>
#include <string.h>

int main(void) {
    if (blood_thread_enter() != 0) return 1;
    uint8_t out[3] = {0};
    assert(ba_add(40, 2) == 42 && blood_last_trap_code() == 0);
    assert(ba_copy_bytes((const uint8_t *)"abc", 3, out, 3) == 3);
    assert(blood_last_trap_code() == 0 && memcmp(out, "abc", 3) == 0);
    blood_thread_leave();
    return 0;
}
