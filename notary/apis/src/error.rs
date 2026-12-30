use codec::{Decode, Encode};
use jsonrpsee::types::ErrorObjectOwned;
use polkadot_sdk::*;
use scale_info::scale;
use sp_core::H256;
use std::str::Utf8Error;

use argon_notary_audit::VerifyError;
use argon_primitives::{tick::Tick, NotebookNumber};

#[derive(Debug, PartialEq, Decode, Encode, Clone, thiserror::Error)]
pub enum Error {
	#[error("Notary not found")]
	NotaryNotFound,
	#[error("Empty Notarization Proposed")]
	EmptyNotarizationProposed,
	#[error("An invalid balance change was submitted ({change_index}.{note_index}): {message}")]
	BalanceChangeError {
		#[codec(compact)]
		change_index: u32,
		#[codec(compact)]
		note_index: u32,
		message: String,
	},
	#[error(
		"Account balance tip invalid (change: {change_index}, expected previous: {stored_tip:?} vs provided: {provided_tip:?})"
	)]
	BalanceTipMismatch {
		#[codec(compact)]
		change_index: u32,
		stored_tip: Option<H256>,
		provided_tip: Option<H256>,
	},
	#[error(
		"Invalid transfer to localchain (expired, already applied, or invalid) for account (change: {change_index}.{note_index})"
	)]
	TransferToLocalchainNotFound {
		#[codec(compact)]
		note_index: u32,
		#[codec(compact)]
		change_index: u32,
	},
	#[error(
		"Invalid amount claimed for Localchain transfer. (change: {change_index}.{note_index}; expected: {amount}, provided: {provided})"
	)]
	TransferToLocalchainInvalidAmount {
		#[codec(compact)]
		note_index: u32,

		#[codec(compact)]
		change_index: u32,

		#[codec(compact)]
		provided: u128,

		#[codec(compact)]
		amount: u128,
	},

	#[error(
		"A notebook ({0}) in this notary failed audit. This notary is paused until it is recovered"
	)]
	NotaryFailedAudit(NotebookNumber),

	#[error(
		"The requested notebook ({notebook_age} ticks old) must be retrieved via an archive host ({archive_host}, max age = {max_age})."
	)]
	HistoryMustUseArchiveHost { max_age: Tick, archive_host: String, notebook_age: Tick },

	#[error("{0}")]
	Database(String),

	#[error("Internal error: {0}")]
	InternalError(String),

	#[error("Block sync error: {0}")]
	BlockSyncError(String),

	#[error("The requested notebook is not finalized. Please retry this operation later.")]
	NotebookNotFinalized,

	#[error("Invalid balance proof requested")]
	InvalidBalanceProofRequested,

	#[error("Missing account origin")]
	MissingAccountOrigin,

	#[error("Invalid proof of previous balance provided")]
	InvalidBalanceProof,

	#[error("Mainchain API error: {0}")]
	MainchainApiError(String),

	#[error("Error verifying balance change: {0}")]
	BalanceChangeVerifyError(VerifyError),

	#[error("Error encoding/decoding: {0}")]
	EncodingError(String),

	#[error("Error serializing to/from json: {0}")]
	JsonError(String),

	#[error(
		"The current notebook has reached the maximum number of transfers it can include. Please wait for the next notebook."
	)]
	MaxNotebookChainTransfersReached,

	#[error("Cross-notary proofs are not implemented yet!!!")]
	CrossNotaryProofsNotImplemented,

	#[error("Unsigned notebook header")]
	UnsignedNotebookHeader,

	#[error("Connected to the wrong mainchain")]
	ChainMismatch,

	#[error("Error with the archive host {0}")]
	ArchiveError(String),

	#[error("Notary supports notebook version {supported_version}, but mainchain requires {required_version}; upgrade the notary")]
	UnsupportedNotebookVersion { required_version: u16, supported_version: u16 },
}

impl From<Error> for i32 {
	fn from(e: Error) -> i32 {
		match e {
			Error::NotaryNotFound => 0,
			Error::BalanceChangeError { .. } => 1,
			Error::BalanceTipMismatch { .. } => 2,
			Error::TransferToLocalchainNotFound { .. } => 3,
			Error::TransferToLocalchainInvalidAmount { .. } => 4,
			Error::Database(_) => 5,
			Error::InternalError(_) => 6,
			Error::BlockSyncError(_) => 7,
			Error::NotebookNotFinalized => 8,
			Error::InvalidBalanceProofRequested => 9,
			Error::MissingAccountOrigin => 10,
			Error::InvalidBalanceProof => 11,
			Error::MainchainApiError(_) => 12,
			Error::BalanceChangeVerifyError(_) => 13,
			Error::EncodingError(_) => 14,
			Error::MaxNotebookChainTransfersReached => 15,
			Error::CrossNotaryProofsNotImplemented => 16,
			Error::UnsignedNotebookHeader => 17,
			Error::EmptyNotarizationProposed => 18,
			Error::JsonError(_) => 19,
			Error::ChainMismatch => 20,
			Error::NotaryFailedAudit(_) => 21,
			Error::HistoryMustUseArchiveHost { .. } => 22,
			Error::ArchiveError(_) => 23,
			Error::UnsupportedNotebookVersion { .. } => 24,
		}
	}
}

impl From<sqlx::Error> for Error {
	fn from(e: sqlx::Error) -> Self {
		Self::Database(e.to_string())
	}
}

impl From<scale::Error> for Error {
	fn from(e: scale::Error) -> Self {
		Self::EncodingError(e.to_string())
	}
}
impl From<subxt::Error> for Error {
	fn from(e: subxt::Error) -> Self {
		Self::MainchainApiError(e.to_string())
	}
}

impl From<serde_json::Error> for Error {
	fn from(e: serde_json::Error) -> Self {
		Self::JsonError(e.to_string())
	}
}

impl From<VerifyError> for Error {
	fn from(e: VerifyError) -> Self {
		Self::BalanceChangeVerifyError(e)
	}
}
impl From<&VerifyError> for Error {
	fn from(e: &VerifyError) -> Self {
		Self::BalanceChangeVerifyError(e.clone())
	}
}

impl From<Utf8Error> for Error {
	fn from(e: Utf8Error) -> Self {
		Self::InternalError(e.to_string())
	}
}

impl From<Error> for ErrorObjectOwned {
	fn from(e: Error) -> Self {
		let data = hex::encode(e.encode());
		let message = e.to_string();
		let code = i32::from(e);

		ErrorObjectOwned::owned(code, message, Some(data))
	}
}

impl TryFrom<ErrorObjectOwned> for Error {
	type Error = ErrorObjectOwned;

	fn try_from(value: ErrorObjectOwned) -> Result<Self, Self::Error> {
		if let Some(data) = value.data() {
			let raw_str: String = serde_json::from_str(data.get()).map_err(|_| value.clone())?;
			let data = hex::decode(raw_str.as_str()).map_err(|_| value.clone())?;

			if let Ok(e) = Self::decode(&mut &data[..]) {
				return Ok(e);
			}
		}
		Err(value.clone())
	}
}
