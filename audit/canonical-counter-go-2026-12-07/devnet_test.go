package hopperclient

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"math/big"
	"os"
	"strings"
	"testing"
)

func receiptKey(t *testing.T, encoded string) Pubkey {
	t.Helper()
	const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
	var value big.Int
	for _, ch := range encoded {
		digit := strings.IndexRune(alphabet, ch)
		if digit < 0 {
			t.Fatalf("invalid base58 character %q", ch)
		}
		value.Mul(&value, big.NewInt(58))
		value.Add(&value, big.NewInt(int64(digit)))
	}
	var key Pubkey
	value.FillBytes(key[:])
	return key
}

func TestFinalizedCounter(t *testing.T) {
	var receipt struct {
		Program, Authority, Counter string
		Bump                        byte
		Transactions                []struct {
			AccountHex     string
			FinalizedCount uint64
		}
	}
	data, err := os.ReadFile("devnet.json")
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(data, &receipt); err != nil {
		t.Fatal(err)
	}
	if len(receipt.Transactions) != 2 {
		t.Fatalf("expected initialize and increment, got %d transactions", len(receipt.Transactions))
	}
	program := receiptKey(t, receipt.Program)
	authority := receiptKey(t, receipt.Authority)
	counter := receiptKey(t, receipt.Counter)
	accounts := InitializeAccounts{Authority: authority}
	address, bump, err := FindInitializeCounterAddress(program, accounts, InitializeArgs{})
	if err != nil || address != counter || bump != receipt.Bump {
		t.Fatalf("derived address %x, bump %d, error %v", address, bump, err)
	}
	create, err := BuildResolvedInitializeInstruction(program, accounts, InitializeArgs{Bump: bump})
	if err != nil {
		t.Fatal(err)
	}
	increment, err := BuildResolvedIncrementInstruction(program, IncrementAccounts{Authority: authority})
	if err != nil {
		t.Fatal(err)
	}
	if create.ProgramID != program || increment.ProgramID != program ||
		!bytes.Equal(create.Data, []byte{0, bump}) || !bytes.Equal(increment.Data, []byte{1}) ||
		len(create.Accounts) != 3 || len(increment.Accounts) != 2 ||
		create.Accounts[1].Pubkey != counter || increment.Accounts[1].Pubkey != counter {
		t.Fatal("generated instructions differ from the finalized calls")
	}
	for i, call := range receipt.Transactions {
		body, err := hex.DecodeString(call.AccountHex)
		if err != nil {
			t.Fatal(err)
		}
		state, err := DecodeCounter(body)
		if err != nil || state.Authority != authority || state.Bump != bump ||
			state.Count != call.FinalizedCount || state.Count != uint64(i) {
			t.Fatalf("transaction %d decoded %+v, error %v", i, state, err)
		}
	}
}
