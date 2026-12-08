package hopperclient

import (
	"bufio"
	"encoding/hex"
	"os"
	"strconv"
	"strings"
	"testing"
)

func TestSDKAddressVectors(t *testing.T) {
	file, err := os.Open(os.Getenv("HOPPER_PDA_VECTORS"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	bytesOf := func(s string) []byte {
		b, err := hex.DecodeString(s)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	scanner := bufio.NewScanner(file)
	var addresses, points int
	for scanner.Scan() {
		f := strings.Fields(scanner.Text())
		if len(f) == 0 || strings.HasPrefix(f[0], "#") {
			continue
		}
		switch f[0] {
		case "pda":
			var seeds [][]byte
			if f[4] != "none" {
				for _, seed := range strings.Split(f[4], ",") {
					seeds = append(seeds, bytesOf(strings.TrimPrefix(seed, "-")))
				}
			}
			wantBump, err := strconv.Atoi(f[2])
			if err != nil {
				t.Fatal(err)
			}
			got, bump, err := findProgramAddress(Pubkey(bytesOf(f[1])), seeds...)
			if err != nil || int(bump) != wantBump || got != Pubkey(bytesOf(f[3])) {
				t.Fatalf("SDK address %d: %x bump %d, error %v", addresses, got, bump, err)
			}
			addresses++
		case "curve":
			got := pdaOnCurve(Pubkey(bytesOf(f[1])))
			if got != (f[2] == "1") {
				t.Fatalf("SDK curve point %s: %v", f[1], got)
			}
			points++
		default:
			t.Fatalf("unknown vector %q", f[0])
		}
	}
	if err := scanner.Err(); err != nil {
		t.Fatal(err)
	}
	if addresses == 0 || points == 0 {
		t.Fatal("empty SDK fixture")
	}
	if _, _, err := findProgramAddress(Pubkey{}, make([][]byte, 16)...); err == nil {
		t.Fatal("accepted 16 seeds")
	}
	if _, _, err := findProgramAddress(Pubkey{}, make([]byte, 33)); err == nil {
		t.Fatal("accepted 33-byte seed")
	}
	t.Logf("matched %d addresses and %d curve points", addresses, points)
}
