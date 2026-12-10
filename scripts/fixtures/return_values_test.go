package hopperclient

import "testing"

func TestTypedReturnData(t *testing.T) {
	level, err := DecodeLevelReturn([]byte{0xd6, 0x10, 0, 0, 0, 0, 0, 0})
	if err != nil || level != 4310 {
		t.Fatalf("level = %d, %v", level, err)
	}
	drift, err := DecodeDriftReturn([]byte{0xe5, 0xff, 0xff, 0xff})
	if err != nil || drift != -27 {
		t.Fatalf("drift = %d, %v", drift, err)
	}
	key := Pubkey{0x5a, 0x80, 0xff}
	keeper, err := DecodeKeeperReturn(key[:])
	if err != nil || keeper != key {
		t.Fatalf("keeper = %x, %v", keeper, err)
	}
	for _, b := range []byte{0, 1} {
		flooding, err := DecodeFloodingReturn([]byte{b})
		if err != nil || flooding != (b == 1) {
			t.Fatalf("flooding = %v, %v", flooding, err)
		}
	}
	stamp, err := DecodeStampReturn([]byte("neap-0412-ab"))
	if err != nil || string(stamp[:]) != "neap-0412-ab" {
		t.Fatalf("stamp = %x, %v", stamp, err)
	}
	for _, n := range []int{0, LevelReturnLen - 1, LevelReturnLen + 1} {
		if _, err := DecodeLevelReturn(make([]byte, n)); err == nil {
			t.Fatalf("accepted %d bytes for a level", n)
		}
	}
}
