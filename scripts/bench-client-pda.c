/* Time complete searches in a generated C header. The fixture varies the
 * account number, not the program or seed format. No RPC, I/O or allocation
 * in the timed loop. Build twice with the same compiler and flags:
 * cc -O2 -std=c11 -I. -DHOPPER_CLIENT='"client.h"' scripts/bench-client-pda.c
 */
#include <inttypes.h>
#include <stdio.h>
#include <time.h>
#include HOPPER_CLIENT

int main(void) {
    const uint8_t vault[] = {'v', 'a', 'u', 'l', 't'};
    uint8_t program[32], number[8], address[32], bump;
    const uint8_t *seeds[] = {vault, number};
    const size_t lengths[] = {sizeof vault, sizeof number};
    uint64_t digest = UINT64_C(14695981039346656037);
    uint32_t attempts = 0;
    const uint32_t searches = 8192;
    memset(program, 42, sizeof program);
    clock_t start = clock();
    for (uint32_t i = 0; i < searches; i++) {
        for (size_t j = 0; j < sizeof number; j++) number[j] = (uint8_t)((uint64_t)i >> (8u * j));
        if (!hopper_find_program_address(seeds, lengths, 2, program, address, &bump)) return 1;
        attempts += 256u - bump;
        for (size_t j = 0; j < sizeof address; j++) digest = (digest ^ address[j]) * UINT64_C(1099511628211);
        digest = (digest ^ bump) * UINT64_C(1099511628211);
    }
    clock_t end = clock();
    if (start == (clock_t)-1 || end == (clock_t)-1 || end <= start) return 2;
    /* solana-pubkey 4.2.1, find_program_address(["vault", i.to_le_bytes()], [42; 32]).
     * A shortcut that changes the search cannot earn a timing. */
    if (attempts != 16393u || digest != UINT64_C(0xcef0c9dfa81f7ee0)) {
        fputs("address or bump differs from the SDK\n", stderr);
        return 1;
    }
    printf("%" PRIu32 " searches, %" PRIu32 " attempts, %016" PRIx64 ", %.3f us/search\n",
           searches, attempts, digest, 1e6 * (double)(end - start) / ((double)CLOCKS_PER_SEC * searches));
    return 0;
}
