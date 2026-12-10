package hopperclient

import (
	"reflect"
	"testing"
)

func TestGroupedAccountOrderAndPrivileges(t *testing.T) {
	dock := Pubkey{}
	for i := range dock {
		dock[i] = 5
	}
	watches := []WatchKeys{
		{Sheet: Pubkey{1}, Signoff: Pubkey{2}, SignoffAs: "Foreman"},
		{Sheet: Pubkey{3}, Signoff: Pubkey{4}, SignoffAs: "Roster"},
	}
	accounts := MusterAccounts{Payroll: Pubkey{6}, Watches: watches, Crew: []HandKeys{{Sheet: Pubkey{7}, Wallet: Pubkey{8}}}}
	ix, err := BuildMusterInstruction(Pubkey{99}, accounts)
	if err != nil {
		t.Fatal(err)
	}
	// The fixed dock repeats once per watch. Only the Foreman variant signs.
	want := []AccountMeta{
		{Pubkey: accounts.Payroll, IsWritable: true}, {Pubkey: Pubkey{1}},
		{Pubkey: Pubkey{2}, IsSigner: true}, {Pubkey: dock}, {Pubkey: Pubkey{3}},
		{Pubkey: Pubkey{4}}, {Pubkey: dock}, {Pubkey: Pubkey{7}, IsWritable: true},
		{Pubkey: Pubkey{8}, IsWritable: true},
	}
	want[0].Layout = "Payroll"
	if !reflect.DeepEqual(ix.Accounts, want) {
		t.Fatalf("Muster metas = %+v, want %+v", ix.Accounts, want)
	}
	watches[0].SignoffAs = "unknown"
	if _, err := BuildMusterInstruction(Pubkey{}, accounts); err == nil {
		t.Fatal("accepted an unknown signoff variant")
	}
}

func TestGroupBoundsAndRemainingAccounts(t *testing.T) {
	pair := []SheetKeys{{Sheet: Pubkey{1}}, {Sheet: Pubkey{2}}}
	extras := []AccountMeta{{Pubkey: Pubkey{3}, IsSigner: true}, {Pubkey: Pubkey{4}, IsWritable: true}}
	accounts := SwapAndCountAccounts{Foreman: Pubkey{9}, Pair: pair, RemainingAccounts: extras}
	ix, err := BuildSwapAndCountInstruction(Pubkey{}, accounts)
	if err != nil || len(ix.Accounts) != 5 || !reflect.DeepEqual(ix.Accounts[3:], extras) {
		t.Fatalf("group and trailing accounts = %+v, err = %v", ix.Accounts, err)
	}
	for _, count := range []int{0, 1, 3} {
		a := accounts
		a.Pair = make([]SheetKeys, count)
		if _, err := BuildSwapAndCountInstruction(Pubkey{}, a); err == nil {
			t.Fatalf("accepted %d groups for a two-group array", count)
		}
	}
	accounts.RemainingAccounts = append(extras, AccountMeta{})
	if _, err := BuildSwapAndCountInstruction(Pubkey{}, accounts); err == nil {
		t.Fatal("accepted too many trailing accounts")
	}
	for _, count := range []int{0, 4, 5} {
		_, err := BuildPayInTurnInstruction(Pubkey{}, PayInTurnAccounts{Crew: make([]HandKeys, count)}, PayInTurnArgs{})
		if (err == nil) != (count <= 4) {
			t.Fatalf("in-turn count %d: %v", count, err)
		}
	}
}
