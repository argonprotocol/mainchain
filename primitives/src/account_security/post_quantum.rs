//! Standard Pure signatures with empty context. The composite payload supplies action separation.

use fips205::{
	slh_dsa_sha2_256s,
	traits::{SerDes, Verifier},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use polkadot_sdk::frame_support::{traits::ConstU32, BoundedVec};

/// Raw FIPS 204 ML-DSA-87 public-key length, in bytes.
pub const ML_DSA_87_PUBLIC_KEY_BYTES: usize = 2592;
/// Raw FIPS 204 ML-DSA-87 signature length, in bytes.
pub const ML_DSA_87_SIGNATURE_BYTES: usize = 4627;

/// Raw FIPS 204 public key; exact length is checked before enrollment or verification.
pub type MlDsa87Public = BoundedVec<u8, ConstU32<{ ML_DSA_87_PUBLIC_KEY_BYTES as u32 }>>;
/// Raw FIPS 204 signature, bounded before allocation during SCALE decoding.
pub type MlDsa87Proof = BoundedVec<u8, ConstU32<{ ML_DSA_87_SIGNATURE_BYTES as u32 }>>;
/// Raw FIPS 205 SHA2-256s public key, containing its seed and root.
pub type SlhDsaSha2256sPublic = BoundedVec<u8, ConstU32<{ slh_dsa_sha2_256s::PK_LEN as u32 }>>;
/// Raw FIPS 205 SHA2-256s signature; kept on the heap rather than inside a large enum.
pub type SlhDsaSha2256sProof = BoundedVec<u8, ConstU32<{ slh_dsa_sha2_256s::SIG_LEN as u32 }>>;

/// Verify Pure ML-DSA-87 using the same portable implementation on native and Wasm targets.
pub fn verify_ml_dsa87(public: &[u8], signature: &[u8], message: &[u8]) -> bool {
	let Ok(public): Result<&[u8; ML_DSA_87_PUBLIC_KEY_BYTES], _> = public.try_into() else {
		return false;
	};
	let Ok(signature): Result<&[u8; ML_DSA_87_SIGNATURE_BYTES], _> = signature.try_into() else {
		return false;
	};
	let public = MLDSA87VerificationKey::new(*public);
	let signature = MLDSA87Signature::new(*signature);
	ml_dsa_87::portable::verify(&public, message, b"", &signature).is_ok()
}

/// Verify Pure SLH-DSA-SHA2-256s. Internal and prehash encodings are not interchangeable.
pub fn verify_slh_dsa_sha2_256s(public: &[u8], signature: &[u8], message: &[u8]) -> bool {
	let Ok(public): Result<[u8; slh_dsa_sha2_256s::PK_LEN], _> = public.try_into() else {
		return false;
	};
	let Ok(signature): Result<&[u8; slh_dsa_sha2_256s::SIG_LEN], _> = signature.try_into() else {
		return false;
	};
	let Ok(public) = slh_dsa_sha2_256s::PublicKey::try_from_bytes(public) else {
		return false;
	};
	public.verify(message, signature, b"")
}

#[cfg(test)]
#[path = "test_vectors.rs"]
mod test_vectors;

#[cfg(test)]
mod tests {
	use super::*;
	use crate::account_security::composite::{Public, PublicKey};
	use codec::{Decode, Encode};

	#[test]
	fn pure_signatures_match_independent_native_implementations() {
		// Public synthetic AWS-LC/OpenSSL vectors; exact versions are in provenance.json.
		let message = hex::decode(test_vectors::MESSAGE_HEX.trim()).unwrap();
		let ml_public = hex::decode(test_vectors::ML_PUBLIC_HEX.trim()).unwrap();
		let ml_signature = hex::decode(test_vectors::ML_SIGNATURE_HEX.trim()).unwrap();
		let slh_public = hex::decode(test_vectors::SLH_PUBLIC_HEX.trim()).unwrap();
		let slh_signature = hex::decode(test_vectors::SLH_SIGNATURE_HEX.trim()).unwrap();
		assert!(verify_ml_dsa87(&ml_public, &ml_signature, &message));
		assert!(verify_slh_dsa_sha2_256s(&slh_public, &slh_signature, &message));
		let public = Public::try_from(vec![
			PublicKey::MlDsa87(ml_public.clone().try_into().unwrap()),
			PublicKey::SlhDsaSha2256s(slh_public.clone().try_into().unwrap()),
		])
		.unwrap();
		assert_eq!(
			hex::encode(public.signer_id().unwrap()),
			"ae437fa8d8ffabbfe576df3ed0f7f963e74bb6dc88a6a6fb0e196130f9156824"
		);
		let mut wrong_message = message.clone();
		wrong_message[511] ^= 1;
		assert!(!verify_ml_dsa87(&ml_public, &ml_signature, &wrong_message));
		assert!(!verify_slh_dsa_sha2_256s(&slh_public, &slh_signature, &wrong_message));
		let mut wrong_ml = ml_signature.clone();
		wrong_ml[0] ^= 1;
		assert!(!verify_ml_dsa87(&ml_public, &wrong_ml, &message));
		let mut wrong_slh = slh_signature.clone();
		wrong_slh[0] ^= 1;
		assert!(!verify_slh_dsa_sha2_256s(&slh_public, &wrong_slh, &message));
	}

	#[test]
	fn proof_lengths_are_bounded_before_verification() {
		assert!(MlDsa87Public::decode(&mut vec![0u8; 2593].encode().as_slice()).is_err());
		assert!(MlDsa87Proof::decode(&mut vec![0u8; 4628].encode().as_slice()).is_err());
		assert!(SlhDsaSha2256sPublic::decode(&mut vec![0u8; 65].encode().as_slice()).is_err());
		assert!(SlhDsaSha2256sProof::decode(&mut vec![0u8; 29793].encode().as_slice()).is_err());
		assert!(!verify_ml_dsa87(&[0; 2591], &[0; 4627], b"exit"));
		assert!(!verify_ml_dsa87(&[0; 2592], &[0; 4626], b"exit"));
		assert!(!verify_slh_dsa_sha2_256s(&[0; 63], &[0; 29792], b"exit"));
		assert!(!verify_slh_dsa_sha2_256s(&[0; 64], &[0; 29791], b"exit"));
	}
}
