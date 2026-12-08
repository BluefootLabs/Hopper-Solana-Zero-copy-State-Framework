/* Check that a generated C header finds the addresses Solana finds.
 *
 * A program-derived address is the SHA-256 of its seeds, a bump, the
 * program and a marker, for the highest bump whose hash is not a point of
 * the ed25519 curve. A generated header does that search itself, in C11
 * with nothing beyond <string.h>, so that it needs no Solana library. A
 * search that is wrong for one input in a thousand gives an account the
 * program refuses, on the one day those seeds come up.
 *
 * crates/hopper-runtime/tests/fixtures/program_address_vectors.txt is a
 * table the Solana SDK wrote: addresses with their seeds and bumps, and
 * byte strings with whether each is a point. `cargo test -p hopper-runtime`
 * holds the SDK and Hopper's Rust search to it. This holds a generated
 * header to it, and its SHA-256 to every message length from 0 to 200.
 *
 *     hopper compile --emit c hopper.manifest.json > client.h
 *     cc -std=c11 -I . -DHOPPER_CLIENT='"client.h"' \
 *         -o check scripts/check-c-derivation.c
 *     ./check crates/hopper-runtime/tests/fixtures/program_address_vectors.txt
 *
 * The header has to be one with an address to find. Only such a header
 * carries the search. Exits 1 if any answer differs. */
#include <stdio.h>
#include <stdlib.h>
#include HOPPER_CLIENT

static int nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    return -1;
}

/* Hexadecimal up to a space, a comma or the end. Returns the count of
 * bytes and moves `*text` past them, or -1 for more than `room`. */
static int unhex(const char **text, uint8_t *out, size_t room) {
    size_t n = 0;
    const char *p = *text;
    while (nibble(p[0]) >= 0 && nibble(p[1]) >= 0) {
        if (n == room) return -1;
        out[n++] = (uint8_t)((nibble(p[0]) << 4) | nibble(p[1]));
        p += 2;
    }
    *text = p;
    return (int)n;
}

/* SHA-256 on its own. The hash of `abc`, then the hash of 0 to 200 letters
 * `a`, so that a message ends at every byte of a block. The 201 hashes
 * are hashed together, a message of 6,432 bytes, and that one hash is
 * compared with the one Python's hashlib gives. */
static unsigned long check_sha256(void) {
    static const uint8_t abc[3] = {'a', 'b', 'c'};
    static const uint8_t abc_hash[32] = {
        0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
        0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
    };
    static const uint8_t every_length[32] = {
        0x1b, 0xe2, 0xd7, 0xd2, 0x91, 0x48, 0x4b, 0xaf, 0x4c, 0x78, 0xd4, 0x63, 0xa6, 0x5b, 0x40, 0xa2,
        0x6c, 0x25, 0x5b, 0x19, 0x46, 0xe5, 0x20, 0x5e, 0xac, 0x8e, 0xda, 0xd6, 0x06, 0xa7, 0x6f, 0xdd,
    };
    static uint8_t hashes[201u * 32u];
    uint8_t letters[200];
    uint8_t digest[32];
    unsigned long bad = 0;
    hopper_sha256(abc, sizeof abc, digest);
    if (memcmp(digest, abc_hash, 32) != 0) {
        printf("PROBLEM sha256 of abc differs\n");
        bad++;
    }
    memset(letters, 'a', sizeof letters);
    for (size_t n = 0; n <= 200u; n++) hopper_sha256(letters, n, hashes + 32u * n);
    hopper_sha256(hashes, sizeof hashes, digest);
    if (memcmp(digest, every_length, 32) != 0) {
        printf("PROBLEM sha256 differs at some length from 0 to 200\n");
        bad++;
    }
    return bad;
}

int main(int argc, char **argv) {
    char line[4096];
    unsigned long addresses = 0;
    unsigned long points = 0;
    unsigned long bad;
    FILE *table;
    if (argc != 2) {
        printf("usage: check <program_address_vectors.txt>\n");
        return 2;
    }
    bad = check_sha256();

    table = fopen(argv[1], "r");
    if (table == NULL) {
        printf("cannot open %s\n", argv[1]);
        return 2;
    }
    while (fgets(line, sizeof line, table) != NULL) {
        const char *p = line;
        if (line[0] == '#' || line[0] == '\n' || line[0] == '\r') continue;
        if (strncmp(line, "curve ", 6) == 0) {
            uint8_t point[32];
            p = line + 6;
            if (unhex(&p, point, 32) != 32 || p[0] != ' ') {
                printf("bad line: %s", line);
                return 2;
            }
            if (hopper_on_curve(point) != (p[1] == '1')) {
                printf("PROBLEM curve test differs: %s", line);
                bad++;
            }
            points++;
        } else if (strncmp(line, "pda ", 4) == 0) {
            uint8_t program[32];
            uint8_t want[32];
            uint8_t found[32];
            uint8_t bump = 0;
            uint8_t seed_bytes[16][32];
            const uint8_t *seeds[16];
            size_t lens[16];
            size_t count = 0;
            unsigned long want_bump;
            char *end;
            p = line + 4;
            if (unhex(&p, program, 32) != 32 || p[0] != ' ') {
                printf("bad line: %s", line);
                return 2;
            }
            want_bump = strtoul(p + 1, &end, 10);
            p = end;
            if (p[0] != ' ') {
                printf("bad line: %s", line);
                return 2;
            }
            p++;
            if (unhex(&p, want, 32) != 32 || p[0] != ' ') {
                printf("bad line: %s", line);
                return 2;
            }
            p++;
            if (strncmp(p, "none", 4) != 0) {
                for (;;) {
                    int n;
                    if (count == 16) {
                        printf("bad line: %s", line);
                        return 2;
                    }
                    if (p[0] == '-') {
                        n = 0;
                        p++;
                    } else {
                        n = unhex(&p, seed_bytes[count], 32);
                    }
                    if (n < 0) {
                        printf("bad line: %s", line);
                        return 2;
                    }
                    seeds[count] = seed_bytes[count];
                    lens[count] = (size_t)n;
                    count++;
                    if (p[0] != ',') break;
                    p++;
                }
            }
            if (!hopper_find_program_address(seeds, lens, count, program, found, &bump)
                || bump != (uint8_t)want_bump || memcmp(found, want, 32) != 0) {
                printf("PROBLEM address differs: %s", line);
                bad++;
            }
            addresses++;
        } else {
            printf("not a line of the table: %s", line);
            return 2;
        }
    }
    fclose(table);
    printf("%lu addresses and %lu curve tests held to the table, %lu differ\n", addresses, points, bad);
    return bad == 0 ? 0 : 1;
}
