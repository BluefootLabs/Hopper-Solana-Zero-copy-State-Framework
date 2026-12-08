package hopperclient

import (
	"bytes"
	"errors"
	"fmt"
	"math"
	"testing"
)

func TestInstructionPrefix(t *testing.T) {
	ix, err := BuildFixedNonceInstruction(Pubkey{}, FixedNonceAccounts{}, FixedNonceArgs{Nonce: 513})
	expected := []byte{1, 254, 0, 127, 31, 32, 128, 254, 1, 2}
	if err != nil || !bytes.Equal(ix.Data, expected) {
		t.Fatalf("wrong instruction: %x, %v", ix.Data, err)
	}
}
func TestVectorsAndStrings(t *testing.T) {
	first := [10]byte{1, 1, 42}
	second := [10]byte{1, 7, 99}
	ix, err := BuildSubmitInstruction(Pubkey{}, SubmitAccounts{}, SubmitArgs{Orders: [][10]byte{first, second}, Nonce: 513})
	expected := []byte{0, 2, 0}
	expected = append(expected, first[:]...)
	expected = append(expected, second[:]...)
	expected = append(expected, 1, 2)
	if err != nil || !bytes.Equal(ix.Data, expected) {
		t.Fatalf("wrong submit: %x, %v", ix.Data, err)
	}
	ix, err = BuildSubmitInstruction(Pubkey{}, SubmitAccounts{}, SubmitArgs{Nonce: 513})
	if err != nil || !bytes.Equal(ix.Data, []byte{0, 0, 0, 1, 2}) {
		t.Fatalf("wrong empty submit: %x, %v", ix.Data, err)
	}
	_, err = BuildSubmitInstruction(Pubkey{}, SubmitAccounts{}, SubmitArgs{Orders: make([][10]byte, 5)})
	if !errors.Is(err, ErrArgumentTooLong) {
		t.Fatalf("five orders were taken: %v", err)
	}
	ix, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Bytes: []byte{42, 99}, Note: "ok"})
	expected = []byte{1, 254, 0, 127, 31, 32, 128, 255, 2, 0, 42, 99, 2, 0, 111, 107}
	if err != nil || !bytes.Equal(ix.Data, expected) {
		t.Fatalf("wrong bytes: %x, %v", ix.Data, err)
	}
	_, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Bytes: make([]byte, 9)})
	if !errors.Is(err, ErrArgumentTooLong) {
		t.Fatalf("nine bytes were taken: %v", err)
	}
	_, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Note: "0123456789abcdefg"})
	if !errors.Is(err, ErrArgumentTooLong) {
		t.Fatalf("a long note was taken: %v", err)
	}
	_, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Note: "\xff"})
	if !errors.Is(err, ErrInvalidString) {
		t.Fatalf("a note that is not UTF-8 was taken: %v", err)
	}
}
func TestRestOfTheData(t *testing.T) {
	ix, err := BuildAttachInstruction(Pubkey{}, AttachAccounts{}, AttachArgs{Nonce: 513, Body: []byte{9, 0, 255}})
	if err != nil || !bytes.Equal(ix.Data, []byte{3, 1, 2, 9, 0, 255}) {
		t.Fatalf("wrong attach: %x, %v", ix.Data, err)
	}
	ix, err = BuildAttachInstruction(Pubkey{}, AttachAccounts{}, AttachArgs{Nonce: 513})
	if err != nil || !bytes.Equal(ix.Data, []byte{3, 1, 2}) {
		t.Fatalf("wrong empty attach: %x, %v", ix.Data, err)
	}
	ix, err = BuildAttachInstruction(Pubkey{}, AttachAccounts{}, AttachArgs{Nonce: 513, Body: make([]byte, 300)})
	if err != nil || len(ix.Data) != AttachDataLen+300 {
		t.Fatalf("wrong long attach: %d, %v", len(ix.Data), err)
	}
}
func TestTypedVectors(t *testing.T) {
	var eight, nine Pubkey
	for i := range eight {
		eight[i] = 8
		nine[i] = 9
	}
	var total [16]byte
	total[12] = 16
	args := TallyArgs{Weights: []uint64{1, math.MaxUint64}, Deltas: []int32{-2, math.MaxInt32}, Flags: []bool{true, false, true}, Members: []Pubkey{eight, nine}, Totals: [][16]byte{total}, Steps: []uint16{513, 7}, Nudges: []int8{-1, 127}}
	ix, err := BuildTallyInstruction(Pubkey{}, TallyAccounts{}, args)
	expected := []byte{4, 2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 2, 0, 254, 255, 255, 255, 255, 255, 255, 127, 3, 0, 1, 0, 1, 2, 0}
	expected = append(expected, eight[:]...)
	expected = append(expected, nine[:]...)
	expected = append(expected, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 2, 0, 1, 2, 7, 0, 2, 0, 255, 127)
	if err != nil || !bytes.Equal(ix.Data, expected) {
		t.Fatalf("wrong tally: %x, %v", ix.Data, err)
	}
	args.Weights = make([]uint64, 4)
	_, err = BuildTallyInstruction(Pubkey{}, TallyAccounts{}, args)
	if !errors.Is(err, ErrArgumentTooLong) {
		t.Fatalf("four weights were taken: %v", err)
	}
}
func TestArgumentSeeds(t *testing.T) {
	var mass [16]byte
	mass[12] = 16
	var program, authority Pubkey
	for i := range program {
		program[i] = 9
		authority[i] = 8
	}
	args := ShelveArgs{Shelf: 513, Serial: 0x0102030405060708, Tilt: -2, Mass: mass, Grade: 7}
	ix, err := BuildResolvedShelveInstruction(program, ShelveAccounts{Authority: authority}, args)
	if err != nil || len(ix.Accounts) != 3 {
		t.Fatalf("shelve accounts: %v, %v", ix.Accounts, err)
	}
	if fmt.Sprintf("%x", ix.Accounts[1].Pubkey) != "231d3ad2875442698b054eba4f8f2852bdf8012d31762f5e4c93f9e43492f173" || fmt.Sprintf("%x", ix.Accounts[2].Pubkey) != "ec343bd3d712cdf1e0cf3d74bafd2de4887c0879d3c88cc4deba81f79973c27d" {
		t.Fatalf("SDK address mismatch: %x, %x", ix.Accounts[1].Pubkey, ix.Accounts[2].Pubkey)
	}
	expected := []byte{5, 1, 2, 8, 7, 6, 5, 4, 3, 2, 1, 254, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 7}
	if err != nil || !bytes.Equal(ix.Data, expected) {
		t.Fatalf("wrong shelve: %x, %v", ix.Data, err)
	}
}
func TestAliasedArguments(t *testing.T) {
	var seven Pubkey
	for i := range seven {
		seven[i] = 7
	}
	limit := uint64(math.MaxUint64 - 1)
	args := FileArgs{Page: 0x01020304, Keeper: seven, Sealed: true, Shift: -5, Cap: &limit, Since: nil, Marks: []uint16{513, 7}, Pages: []uint32{1, 0x0A0B0C0D}}
	ix, err := BuildFileInstruction(Pubkey{}, FileAccounts{}, args)
	expected := []byte{7, 4, 3, 2, 1}
	expected = append(expected, seven[:]...)
	expected = append(expected, 1, 251, 255, 255, 255, 255, 255, 255, 255, 1, 254, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 2, 0, 1, 2, 7, 0, 2, 0, 1, 0, 0, 0, 13, 12, 11, 10)
	if err != nil || !bytes.Equal(ix.Data, expected) {
		t.Fatalf("wrong file: %x, %v", ix.Data, err)
	}
}
