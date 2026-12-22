/* Fake library with a rejected ABI major. */
#include <stdint.h>

uint32_t audiocpp_abi_version(void) {
    return (1u << 16) | (0u << 8) | 0u;
}

const char *audiocpp_last_error(void) { return "bad abi"; }
