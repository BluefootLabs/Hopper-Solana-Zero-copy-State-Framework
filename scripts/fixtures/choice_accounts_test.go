package hopperclient

import (
	"reflect"
	"testing"
)

func TestApproverVariantSelectsSigner(t *testing.T) {
	for _, tc := range []struct {
		variant string
		signer  bool
	}{
		{"Harbormaster", true},
		{"Board", false},
		{"", false},
	} {
		accounts := SettleAccounts{Approver: Pubkey{1}, ApproverAs: tc.variant}
		ix, err := BuildSettleInstruction(Pubkey{99}, accounts, SettleArgs{Nights: 1})
		if err != nil || ix.Accounts[0].Pubkey != accounts.Approver || ix.Accounts[0].IsSigner != tc.signer {
			t.Fatalf("approver %q: instruction = %+v, err = %v", tc.variant, ix, err)
		}
	}
	if _, err := BuildSettleInstruction(Pubkey{}, SettleAccounts{ApproverAs: "Visitor"}, SettleArgs{}); err == nil {
		t.Fatal("accepted an unknown approver variant")
	}
}

func TestOptionalChoiceKeepsOmissionReadonly(t *testing.T) {
	program := Pubkey{99}
	accounts := InspectAccounts{Witness: program, WitnessAs: "Harbormaster"}
	ix, err := BuildInspectInstruction(program, accounts, InspectArgs{})
	if err != nil || ix.Accounts[1].IsSigner || ix.Accounts[1].IsWritable {
		t.Fatalf("omitted witness = %+v, err = %v", ix, err)
	}
	accounts.Witness = Pubkey{8}
	args := InspectArgs{Berth: 7}
	keys, bumps, err := ResolveInspectAccountsWithBumps(program, accounts, args)
	if err != nil {
		t.Fatal(err)
	}
	args.Bump = bumps.Slip
	ix, err = BuildInspectInstruction(program, keys, args)
	want, bump, findErr := FindInspectSlipAddress(program, accounts, args)
	if findErr != nil || keys.Slip != want || bumps.Slip != bump {
		t.Fatalf("resolved slip = %x bump %d, want %x bump %d", keys.Slip, bumps.Slip, want, bump)
	}
	if err != nil || ix.Data[len(ix.Data)-1] != bump || !ix.Accounts[1].IsSigner {
		t.Fatalf("present witness = %+v, err = %v", ix, err)
	}
	original, err := BuildResolvedInspectInstruction(program, accounts, args)
	if err != nil || !reflect.DeepEqual(ix, original) {
		t.Fatalf("resolved builder disagrees with single-pass instruction: %+v, %v", original, err)
	}
}

// Run with -benchtime=8192x to measure the same sequence of PDA searches.
func BenchmarkInspectAddressResolution(b *testing.B) {
	program, accounts := Pubkey{99}, InspectAccounts{Witness: Pubkey{8}, WitnessAs: "Harbormaster"}
	b.Run("find_then_resolve", func(b *testing.B) {
		b.ReportAllocs()
		for i := 0; i < b.N; i++ {
			args := InspectArgs{Berth: uint16(i)}
			_, bump, err := FindInspectSlipAddress(program, accounts, args)
			if err != nil {
				b.Fatal(err)
			}
			args.Bump = bump
			if _, err := BuildResolvedInspectInstruction(program, accounts, args); err != nil {
				b.Fatal(err)
			}
		}
	})
	b.Run("resolve_with_bumps", func(b *testing.B) {
		b.ReportAllocs()
		for i := 0; i < b.N; i++ {
			args := InspectArgs{Berth: uint16(i)}
			keys, bumps, err := ResolveInspectAccountsWithBumps(program, accounts, args)
			if err != nil {
				b.Fatal(err)
			}
			args.Bump = bumps.Slip
			if _, err := BuildInspectInstruction(program, keys, args); err != nil {
				b.Fatal(err)
			}
		}
	})
}
