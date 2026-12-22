/* Minimal fake libaudiocpp for ABI probe tests. Not a real engine. */
#include <stdint.h>

uint32_t audiocpp_abi_version(void) {
    return (0u << 16) | (7u << 8) | 0u;
}

const char *audiocpp_last_error(void) { return ""; }
const char *audiocpp_build_version(void) { return "fake-0.7.0"; }
