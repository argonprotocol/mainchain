use crate::{
	mock::{LocalchainTransfer as LocalchainTransferPallet, *},
	pallet::{ExpiringTransfersOutByNotary, NextTransferId},
	Error, Event,
};
use argon_primitives::{
	notebook::{AccountOrigin, ChainTransfer, NotebookHeader},
	tick::Tick,
	NotebookEventHandler,
};
use frame_support::{assert_noop, assert_ok};
use pallet_prelude::*;
use sp_core::bounded_vec;
use sp_keyring::Sr25519Keyring::Bob;
use sp_runtime::{testing::H256, TokenError};

#[test]
fn it_can_send_funds_to_localchain() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		// Go past genesis block so events get deposited
		System::set_block_number(1);
		set_argons(&who, 5000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			1000,
			1,
		));
		assert_eq!(Balances::free_balance(&who), 4000);
		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick)[0], 1);
		assert_eq!(NextTransferId::<Test>::get(), Some(2));
	});
}

#[test]
fn it_rejects_invalid_notary_transfer() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 1000);

		assert_noop!(
			LocalchainTransferPallet::send_to_localchain(RuntimeOrigin::signed(who), 1000, 99),
			Error::<Test>::InvalidNotaryUsedForTransfer
		);
	});
}

#[test]
fn it_rejects_transfer_below_minimum_balance() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 1_000);
		ExistentialDeposit::set(100);

		assert_noop!(
			LocalchainTransferPallet::send_to_localchain(RuntimeOrigin::signed(who), 99, 1),
			TokenError::BelowMinimum
		);
	});
}

#[test]
fn it_rejects_locked_notary_transfer() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 1000);
		LockedNotaries::set([(1, 1)].into_iter().collect());

		assert_noop!(
			LocalchainTransferPallet::send_to_localchain(RuntimeOrigin::signed(who), 1000, 1),
			Error::<Test>::NotaryLockedForTransfer
		);
	});
}

#[test]
fn it_allows_you_to_transfer_full_balance() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		// Go past genesis block so events get deposited
		System::set_block_number(1);
		System::inc_account_nonce(&who);
		set_argons(&who, 5000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			5000,
			1,
		));
		assert_eq!(Balances::free_balance(&who), 0);
		assert!(!System::account_exists(&who));
	});
}

#[test]
fn it_expires_transfers_when_notebook_tick_advances_past_expiration() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		// Go past genesis block so events get deposited
		System::set_block_number(1);
		set_argons(&who, 2000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			2000,
			1,
		));
		assert_eq!(Balances::free_balance(&who), 0);
		assert!(!System::account_exists(&who));
		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick)[0], 1);

		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: expires_tick + 1,
			chain_transfers: bounded_vec![],
			changed_accounts_root: H256::random(),
			changed_account_origins: bounded_vec![],
			version: 1,
			tax: 0,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});
		assert!(System::account_exists(&who));
		assert_eq!(Balances::free_balance(&who), 2000);
	});
}

#[test]
fn a_failed_refund_observer_preserves_escrow_and_retries_the_request() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 2_000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			2_000,
			1,
		));
		let expiration = 1 + TransferExpirationTicks::get();
		let header = NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: expiration + 1,
			chain_transfers: bounded_vec![],
			changed_accounts_root: H256::zero(),
			changed_account_origins: bounded_vec![],
			version: 1,
			tax: 0,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::zero(),
			secret_hash: H256::zero(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		};
		let escrow = LocalchainTransferPallet::notary_account_id(1);
		let before = Balances::free_balance(&escrow);
		RejectTransferRefund::set(true);
		LocalchainTransferPallet::notebook_submitted(&header);
		assert_eq!(Balances::free_balance(&who), 0);
		assert_eq!(Balances::free_balance(&escrow), before);
		assert!(crate::PendingTransfersOut::<Test>::contains_key(1));
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expiration).as_slice(), &[1]);

		RejectTransferRefund::set(false);
		LocalchainTransferPallet::notebook_submitted(&header);
		assert_eq!(Balances::free_balance(&who), 2_000);
		assert!(!crate::PendingTransfersOut::<Test>::contains_key(1));
		assert!(!ExpiringTransfersOutByNotary::<Test>::contains_key(1, expiration));
		LocalchainTransferPallet::notebook_submitted(&header);
		assert_eq!(Balances::free_balance(&who), 2_000);
	});
}

#[test]
fn it_does_not_expire_transfers_without_notebook_submission() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 2000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			2000,
			1,
		));
		assert_eq!(Balances::free_balance(&who), 0);

		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		NotebookTick::set(expires_tick + 10);
		LocalchainTransferPallet::on_finalize(System::block_number());

		assert_eq!(Balances::free_balance(&who), 0);
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick), vec![1]);
	});
}

#[test]
fn it_can_handle_multiple_transfer() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		// Go past genesis block so events get deposited
		MaxPendingTransfersOutPerBlock::set(2);
		System::set_block_number(1);
		set_argons(&who, 5000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			1000,
			1,
		));
		System::inc_account_nonce(&who);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			700,
			1,
		),);
		assert_eq!(Balances::free_balance(&who), 3300);
		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick), vec![1, 2]);

		System::inc_account_nonce(&who);
		// We have a max number of transfers out per block
		assert_noop!(
			LocalchainTransferPallet::send_to_localchain(
				RuntimeOrigin::signed(who.clone()),
				1200,
				1,
			),
			Error::<Test>::MaxBlockTransfersExceeded
		);
	});
}

#[test]
fn it_rejects_transfer_id_reuse_when_wrapped() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		MaxPendingTransfersOutPerBlock::set(3);
		System::set_block_number(1);
		set_argons(&who, 5000);

		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			1000,
			1,
		));
		assert_eq!(NextTransferId::<Test>::get(), Some(2));

		NextTransferId::<Test>::set(Some(u32::MAX));
		System::inc_account_nonce(&who);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			1000,
			1,
		));
		assert_eq!(NextTransferId::<Test>::get(), Some(1));

		System::inc_account_nonce(&who);
		assert_noop!(
			LocalchainTransferPallet::send_to_localchain(
				RuntimeOrigin::signed(who.clone()),
				1000,
				1,
			),
			Error::<Test>::NoAvailableTransferId
		);

		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick), vec![1, u32::MAX]);
	});
}

#[test]
fn it_can_handle_transfers_in() {
	MaxNotebookBlocksToRemember::set(2);
	new_test_ext().execute_with(|| {
		// Go past genesis block so events get deposited
		System::set_block_number(1);
		let who = Bob.to_account_id();
		set_argons(&who, 5000);
		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			5000,
			1,
		));
		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick)[0], 1);

		let changed_accounts_root = H256::random();
		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: 1,
			chain_transfers: bounded_vec![ChainTransfer::ToLocalchain { transfer_id: 1 }],
			changed_accounts_root,
			changed_account_origins: bounded_vec![AccountOrigin {
				notebook_number: 1,
				account_uid: 1
			}],
			version: 1,
			tax: 0,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),

			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});

		assert_eq!(ExpiringTransfersOutByNotary::<Test>::get(1, expires_tick).len(), 0);
		assert_eq!(Balances::free_balance(&who), 0);

		let escrow = LocalchainTransferPallet::notary_account_id(1);
		RejectTransferIn::set(true);
		assert_noop!(
			LocalchainTransferPallet::transfer_funds_to_mainchain(&escrow, &who, 5000),
			DispatchError::Other("investment accounting unavailable")
		);
		assert_eq!(Balances::free_balance(&who), 0);
		assert_eq!(Balances::free_balance(&escrow), 5000);
		RejectTransferIn::set(false);

		let change_root_2 = H256::random();
		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 2,
			tick: 2,
			chain_transfers: bounded_vec![ChainTransfer::ToMainchain {
				account_id: who.clone(),
				amount: 5000
			}],
			changed_accounts_root: change_root_2,
			changed_account_origins: bounded_vec![AccountOrigin {
				notebook_number: 1,
				account_uid: 1
			}],
			version: 1,
			tax: 0,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});
		assert_eq!(Balances::free_balance(&who), 5000);
	});
}

#[test]
fn it_reduces_circulation_on_tax() {
	MaxNotebookBlocksToRemember::set(2);
	new_test_ext().execute_with(|| {
		// Go past genesis block so events get deposited
		System::set_block_number(1);
		let who = LocalchainTransferPallet::notary_account_id(1);
		set_argons(&who, 25000);
		assert_eq!(Balances::total_issuance(), 25_000);

		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: 1,
			chain_transfers: bounded_vec![],
			changed_accounts_root: H256::random(),
			changed_account_origins: bounded_vec![],
			version: 1,
			tax: 2000,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});

		assert_eq!(Balances::total_issuance(), 23_000);
		assert_eq!(Balances::free_balance(&who), 23_000);
	})
}

#[test]
fn it_doesnt_allow_a_notary_balance_to_go_negative() {
	new_test_ext().execute_with(|| {
		// Go past genesis block so events get deposited
		System::set_block_number(2);

		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: 0,
			chain_transfers: bounded_vec![ChainTransfer::ToMainchain {
				account_id: Bob.to_account_id(),
				amount: 5000
			}],
			changed_accounts_root: H256::random(),
			changed_account_origins: bounded_vec![],
			version: 1,
			tax: 0,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});
		System::assert_last_event(
			Event::<Test>::TransferFromLocalchainError {
				notary_id: 1,
				notebook_number: 1,
				amount: 5000,
				account_id: Bob.to_account_id(),
				error: Error::<Test>::InsufficientNotarizedFunds.into(),
			}
			.into(),
		);
	});
}

#[test]
fn it_emits_taxation_error_when_burn_fails() {
	MaxNotebookBlocksToRemember::set(2);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		// Notary escrow has no funds — burn will fail
		let issuance_before = Balances::total_issuance();

		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: 1,
			chain_transfers: bounded_vec![],
			changed_accounts_root: H256::random(),
			changed_account_origins: bounded_vec![],
			version: 1,
			tax: 5000,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});

		// Total issuance unchanged — burn failed, nothing burned
		assert_eq!(Balances::total_issuance(), issuance_before);
		System::assert_has_event(
			Event::<Test>::TaxationError {
				notary_id: 1,
				notebook_number: 1,
				tax: 5000,
				error: sp_runtime::TokenError::FundsUnavailable.into(),
			}
			.into(),
		);
	});
}

#[test]
fn it_partially_burns_tax_when_escrow_is_low() {
	MaxNotebookBlocksToRemember::set(2);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let who = LocalchainTransferPallet::notary_account_id(1);
		// Fund escrow with less than the tax (but above ED so burn can occur)
		set_argons(&who, 15_000);

		LocalchainTransferPallet::notebook_submitted(&NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: 1,
			chain_transfers: bounded_vec![],
			changed_accounts_root: H256::random(),
			changed_account_origins: bounded_vec![],
			version: 1,
			tax: 20_000,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::random(),
			secret_hash: H256::random(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		});

		// Should have burned what it could (balance minus ED=10_000 to preserve account)
		assert!(Balances::total_issuance() < 15_000);
		// Error event emitted for the shortfall
		System::assert_has_event(
			Event::<Test>::TaxationError {
				notary_id: 1,
				notebook_number: 1,
				tax: 20_000,
				error: sp_runtime::TokenError::FundsUnavailable.into(),
			}
			.into(),
		);
	});
}

#[test]
fn it_rejects_zero_amount_transfers() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 5000);
		assert_noop!(
			LocalchainTransferPallet::send_to_localchain(RuntimeOrigin::signed(who), 0, 1),
			Error::<Test>::InsufficientFunds
		);
	});
}

#[test]
fn it_makes_escrow_account_permanent() {
	new_test_ext().execute_with(|| {
		let who = Bob.to_account_id();
		System::set_block_number(1);
		set_argons(&who, 5000);

		let escrow = LocalchainTransferPallet::notary_account_id(1);
		assert_eq!(System::providers(&escrow), 0);

		assert_ok!(LocalchainTransferPallet::send_to_localchain(
			RuntimeOrigin::signed(who.clone()),
			2000,
			1,
		));
		// escrow has a provider ref and can't be reaped
		assert!(System::providers(&escrow) > 0);

		// even after draining the balance, the account persists
		let expires_tick: Tick = 1 + TransferExpirationTicks::get();
		let header = NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: expires_tick + 1,
			tax: 0,
			chain_transfers: bounded_vec![],
			changed_accounts_root: H256::random(),
			changed_account_origins: bounded_vec![],
			version: 1,
			block_votes_root: H256::random(),
			block_votes_count: 0,
			blocks_with_votes: bounded_vec![],
			block_voting_power: 0,
			secret_hash: H256::random(),
			parent_secret: None,
			domains: bounded_vec![],
		};
		<LocalchainTransferPallet as NotebookEventHandler>::notebook_submitted(&header);

		// funds refunded back to user
		assert_eq!(Balances::free_balance(&who), 5000);
		// escrow still exists (not reaped)
		assert!(System::account_exists(&escrow));
	});
}
