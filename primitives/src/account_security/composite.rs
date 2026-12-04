//! All component keys approve together; the account's quorum counts this signer once.

use alloc::vec::Vec;
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use fips205::slh_dsa_sha2_256s::PK_LEN as SLH_PUBLIC_KEY_BYTES;
use polkadot_sdk::{
	frame_support::{traits::ConstU32, BoundedVec},
	sp_core::{ecdsa, hashing::blake2_256},
	sp_runtime::{
		traits::{IdentifyAccount, Verify},
		AccountId32, MultiSigner,
	},
};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};

use super::{
	post_quantum::{
		verify_ml_dsa87, verify_slh_dsa_sha2_256s, MlDsa87Proof, MlDsa87Public,
		SlhDsaSha2256sProof, SlhDsaSha2256sPublic, ML_DSA_87_PUBLIC_KEY_BYTES,
	},
	P256Public, P256Signature,
};
use crate::Signature as AccountSignature;

/// Maximum component keys required by a single exit signer, separate from account quorum.
pub const MAX_KEYS: u32 = 3;

/// Domain separating a composite approval identity from native accounts and individual keys.
pub const SIGNER_DOMAIN: &[u8] = b"argon:account-security:composite:v1";

/// Each component commits its algorithm and public-key bytes before forming the composite ID.
pub const KEY_DOMAIN: &[u8] = b"argon:account-security:composite-key:v1";

/// Domain separating component approvals from ordinary transaction and individual approvals.
pub const SIGNATURE_DOMAIN: &[u8] = b"argon:account-security:composite-signature:v1";

/// A component's public key and algorithm, both committed in the composite signer identity.
#[derive(
	Clone,
	Debug,
	Eq,
	PartialEq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	TypeInfo,
	Serialize,
	Deserialize,
)]
pub enum PublicKey {
	/// A public key for one of the native transaction signature schemes.
	#[codec(index = 0)]
	Account(MultiSigner),
	/// Canonical compressed SEC1 P-256 key used by hardware-backed approval signers.
	#[codec(index = 1)]
	P256(P256Public),
	/// Standard Pure ML-DSA-87, with an exact 2,592-byte public key.
	#[codec(index = 2)]
	MlDsa87(MlDsa87Public),
	/// Standard Pure SLH-DSA-SHA2-256s, with an exact 64-byte public key.
	#[codec(index = 3)]
	SlhDsaSha2256s(SlhDsaSha2256sPublic),
}

impl MaxEncodedLen for PublicKey {
	fn max_encoded_len() -> usize {
		// MultiSigner has one variant tag and at most a 33-byte SEC1 public key.
		let account = 1 + ecdsa::Public::max_encoded_len();
		1 + account
			.max(P256Public::max_encoded_len())
			.max(MlDsa87Public::max_encoded_len())
			.max(SlhDsaSha2256sPublic::max_encoded_len())
	}
}

/// Ordered, distinct component keys identifying one approval signer. Every key is required.
#[derive(
	Clone,
	Debug,
	Eq,
	PartialEq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
	Serialize,
	Deserialize,
)]
pub struct Public {
	/// Two or three keys, in enrollment order. Changing any key or its order changes identity.
	pub keys: BoundedVec<PublicKey, ConstU32<MAX_KEYS>>,
}

/// A single component proof. This enum deliberately cannot contain another composite.
#[derive(
	Clone,
	Debug,
	Eq,
	PartialEq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
	Serialize,
	Deserialize,
)]
pub enum KeySignature {
	/// Ordinary account proof; its scheme must match the enrolled public key's scheme.
	#[codec(index = 0)]
	Account(AccountSignature),
	/// Recoverable P-256 proof over SHA-256 of the same approval payload as the other keys.
	#[codec(index = 1)]
	P256(P256Signature),
	/// Exact 4,627-byte standard Pure ML-DSA-87 proof, using empty context.
	#[codec(index = 2)]
	MlDsa87(MlDsa87Proof),
	/// Exact 29,792-byte standard Pure SLH-DSA-SHA2-256s proof, using empty context.
	#[codec(index = 3)]
	SlhDsaSha2256s(SlhDsaSha2256sProof),
}

/// Detached approval by one composite signer, with one proof per enrolled key in the same order.
#[derive(
	Clone,
	Debug,
	Eq,
	PartialEq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
	Serialize,
	Deserialize,
)]
pub struct Signature {
	/// Full key commitment whose identity is stored in the account's existing signer set.
	pub public: Public,
	/// All component signatures over the canonical approval payload; no partial approvals count.
	pub signatures: BoundedVec<KeySignature, ConstU32<MAX_KEYS>>,
}

impl Public {
	/// Derive the enrolled identity, requiring at least two distinct component keys.
	pub fn signer_id(&self) -> Option<AccountId32> {
		if !self.has_valid_keys() {
			return None;
		}
		let commitments: Vec<_> = self
			.keys
			.iter()
			.map(|key| (KEY_DOMAIN, key).using_encoded(blake2_256))
			.collect();
		Some((SIGNER_DOMAIN, commitments).using_encoded(blake2_256).into())
	}

	fn has_valid_keys(&self) -> bool {
		if self.keys.len() < 2 {
			return false;
		}
		for (index, key) in self.keys.iter().enumerate() {
			match key {
				PublicKey::MlDsa87(public) if public.len() != ML_DSA_87_PUBLIC_KEY_BYTES =>
					return false,
				PublicKey::SlhDsaSha2256s(public) if public.len() != SLH_PUBLIC_KEY_BYTES =>
					return false,
				_ => {},
			}
			if self.keys[..index].contains(key) {
				return false;
			}
		}
		true
	}
}

impl Signature {
	/// Verify the enrolled identity and every component. The caller counts one successful signer.
	pub fn verify(&self, message: &[u8], signer: &AccountId32) -> bool {
		if self.public.signer_id().as_ref() != Some(signer) {
			return false;
		}
		if self.signatures.len() != self.public.keys.len() {
			return false;
		}
		let message = signing_payload(signer, message);
		self.public.keys.iter().zip(&self.signatures).all(|(public, signature)| {
			match (public, signature) {
				(PublicKey::Account(public), KeySignature::Account(signature)) => {
					let matches_scheme = matches!(
						(public, signature),
						(MultiSigner::Ed25519(_), AccountSignature::Ed25519(_)) |
							(MultiSigner::Sr25519(_), AccountSignature::Sr25519(_)) |
							(MultiSigner::Ecdsa(_), AccountSignature::Ecdsa(_)) |
							(MultiSigner::Eth(_), AccountSignature::Eth(_))
					);
					if !matches_scheme {
						return false;
					}
					signature.verify(message.as_slice(), &public.clone().into_account())
				},
				(PublicKey::P256(public), KeySignature::P256(signature)) =>
					signature.recover(&message).is_ok_and(|recovered| &recovered == public),
				(PublicKey::MlDsa87(public), KeySignature::MlDsa87(signature)) =>
					verify_ml_dsa87(public, signature, &message),
				(PublicKey::SlhDsaSha2256s(public), KeySignature::SlhDsaSha2256s(signature)) =>
					verify_slh_dsa_sha2_256s(public, signature, &message),
				_ => false,
			}
		})
	}
}

/// Bytes each component signs, committing to the entire composite and canonical account action.
/// These are raw signing bytes, not a native transaction payload for hardware clear signing.
pub fn signing_payload(signer: &AccountId32, approval_payload: &[u8]) -> Vec<u8> {
	(SIGNATURE_DOMAIN, signer, approval_payload).encode()
}

impl TryFrom<Vec<PublicKey>> for Public {
	type Error = &'static str;

	fn try_from(keys: Vec<PublicKey>) -> Result<Self, Self::Error> {
		let keys = keys.try_into().map_err(|_| "A composite signer accepts at most three keys")?;
		let public = Self { keys };
		if !public.has_valid_keys() {
			return Err("A composite signer requires two or three distinct keys");
		}
		Ok(public)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::account_security::ApprovalSignature;
	use alloc::vec;
	use fips205::{
		slh_dsa_sha2_256s,
		traits::{KeyGen, SerDes, Signer as SlhSigner},
	};
	use libcrux_ml_dsa::ml_dsa_87;
	use p256::ecdsa::{signature::Signer, Signature as DeviceSignature, SigningKey};
	use polkadot_sdk::sp_core::{ed25519, sr25519, Pair};
	use rand_chacha::{rand_core::SeedableRng, ChaCha20Rng};

	#[test]
	fn classical_lattice_and_hash_signatures_are_all_required() {
		let message = b"hybrid account exit";
		let device = SigningKey::from_bytes((&[31; 32]).into()).unwrap();
		let device_public =
			P256Public::from_sec1_bytes(device.verifying_key().to_encoded_point(true).as_bytes())
				.unwrap();
		let ml = ml_dsa_87::portable::generate_key_pair([32; 32]);
		let (slh_public, slh_secret) =
			slh_dsa_sha2_256s::KG::keygen_from_seed(&[33; 32], &[34; 32], &[35; 32]);
		let public = Public::try_from(vec![
			PublicKey::P256(device_public),
			PublicKey::MlDsa87(ml.verification_key.as_slice().to_vec().try_into().unwrap()),
			PublicKey::SlhDsaSha2256s(slh_public.into_bytes().to_vec().try_into().unwrap()),
		])
		.unwrap();
		let signer = public.signer_id().unwrap();
		let payload = signing_payload(&signer, message);
		let device_signature: DeviceSignature = device.sign(&payload);
		let ml_signature =
			ml_dsa_87::portable::sign(&ml.signing_key, &payload, b"", [36; 32]).unwrap();
		let slh_signature = slh_secret
			.try_sign_with_rng(&mut ChaCha20Rng::from_seed([37; 32]), &payload, b"", true)
			.unwrap();
		let proof = Signature {
			public,
			signatures: vec![
				KeySignature::P256(
					P256Signature::from_device_signature(
						&payload,
						&device_signature.to_bytes().into(),
						&device_public,
					)
					.unwrap(),
				),
				KeySignature::MlDsa87(ml_signature.as_slice().to_vec().try_into().unwrap()),
				KeySignature::SlhDsaSha2256s(slh_signature.to_vec().try_into().unwrap()),
			]
			.try_into()
			.unwrap(),
		};
		assert!(proof.verify(message, &signer));
		assert!(!proof.verify(b"another exit", &signer));
		assert_eq!(Signature::decode(&mut proof.encode().as_slice()).unwrap(), proof);
		for index in 0..3 {
			let mut missing = proof.clone();
			missing.signatures.remove(index);
			assert!(!missing.verify(message, &signer));
		}
		let mut invalid = proof.clone();
		let KeySignature::MlDsa87(signature) = &mut invalid.signatures[1] else { unreachable!() };
		signature[0] ^= 1;
		assert!(!invalid.verify(message, &signer));
		let mut invalid = proof.clone();
		let KeySignature::SlhDsaSha2256s(signature) = &mut invalid.signatures[2] else {
			unreachable!()
		};
		signature[0] ^= 1;
		assert!(!invalid.verify(message, &signer));
		let mut truncated = proof.clone();
		let KeySignature::SlhDsaSha2256s(signature) = &mut truncated.signatures[2] else {
			unreachable!()
		};
		signature.pop();
		assert!(!truncated.verify(message, &signer));
	}

	#[test]
	fn every_key_is_required_and_bound_to_one_composite_identity() {
		let message = b"composite account exit";
		let ed = ed25519::Pair::from_seed(&[11; 32]);
		let sr = sr25519::Pair::from_seed(&[12; 32]);
		let device = SigningKey::from_bytes((&[13; 32]).into()).unwrap();
		let device_public =
			P256Public::from_sec1_bytes(device.verifying_key().to_encoded_point(true).as_bytes())
				.unwrap();
		let keys = [
			PublicKey::Account(MultiSigner::from(ed.public())),
			PublicKey::Account(MultiSigner::from(sr.public())),
			PublicKey::P256(device_public),
		];
		for count in [2, 3] {
			let public = Public::try_from(keys[..count].to_vec()).unwrap();
			let signer = public.signer_id().unwrap();
			let payload = signing_payload(&signer, message);
			let device_signature: DeviceSignature = device.sign(&payload);
			let signatures = [
				KeySignature::Account(ed.sign(&payload).into()),
				KeySignature::Account(sr.sign(&payload).into()),
				KeySignature::P256(
					P256Signature::from_device_signature(
						&payload,
						&device_signature.to_bytes().into(),
						&device_public,
					)
					.unwrap(),
				),
			];
			let signature =
				Signature { public, signatures: signatures[..count].to_vec().try_into().unwrap() };
			let approval = ApprovalSignature::Composite(signature.clone());
			assert!(approval.verify(message.as_slice(), &signer));
			assert!(!approval.verify(b"changed exit".as_slice(), &signer));
			assert!(!approval.verify(message.as_slice(), &ed.public().0.into()));

			for index in 0..count {
				let mut missing = signature.clone();
				missing.signatures.remove(index);
				assert!(!missing.verify(message, &signer));

				let mut invalid = signature.clone();
				invalid.signatures[index] = KeySignature::Account(ed.sign(b"different").into());
				assert!(!invalid.verify(message, &signer));
			}

			let mut reordered = signature.clone();
			reordered.public.keys.as_mut().swap(0, 1);
			reordered.signatures.as_mut().swap(0, 1);
			assert!(!reordered.verify(message, &signer));
			assert!(!reordered.verify(message, &reordered.public.signer_id().unwrap()));
			assert!(!AccountSignature::Ed25519(ed.sign(&payload))
				.verify(message.as_slice(), &MultiSigner::from(ed.public()).into_account()));

			let encoded = approval.encode();
			assert_eq!(encoded[0], 5);
			assert_eq!(ApprovalSignature::decode(&mut encoded.as_slice()).unwrap(), approval);
			assert!(AccountSignature::decode(&mut encoded.as_slice()).is_err());
			assert_eq!(
				serde_json::from_value::<ApprovalSignature>(
					serde_json::to_value(&approval).unwrap()
				)
				.unwrap(),
				approval
			);
		}
	}

	#[test]
	fn empty_repeated_and_oversized_key_sets_cannot_authorize() {
		let pair = sr25519::Pair::from_seed(&[14; 32]);
		let key = PublicKey::Account(MultiSigner::from(pair.public()));
		assert!(Public::try_from(vec![]).is_err());
		assert!(Public::try_from(vec![key.clone()]).is_err());
		assert!(Public::try_from(vec![key.clone(), key.clone()]).is_err());
		assert!(Public::try_from(vec![key.clone(); 4]).is_err());

		let empty = Signature {
			public: Public { keys: Default::default() },
			signatures: Default::default(),
		};
		let empty_id: AccountId32 =
			(SIGNER_DOMAIN, &empty.public.keys).using_encoded(blake2_256).into();
		assert!(!empty.verify(b"exit", &empty_id));
		let repeated = Public { keys: vec![key.clone(), key.clone()].try_into().unwrap() };
		assert!(repeated.signer_id().is_none());
		assert!(Public::decode(&mut vec![key; 4].encode().as_slice()).is_err());
	}

	#[test]
	fn account_signature_scheme_must_match_the_enrolled_key() {
		let message = b"exit";
		let first = ed25519::Pair::from_seed(&[15; 32]);
		let second = ed25519::Pair::from_seed(&[16; 32]);
		// Native Ed25519 and Sr25519 identities both use the raw 32-byte public key.
		let public = Public::try_from(vec![
			PublicKey::Account(MultiSigner::Sr25519(sr25519::Public::from_raw(first.public().0))),
			PublicKey::Account(MultiSigner::from(second.public())),
		])
		.unwrap();
		let signer = public.signer_id().unwrap();
		let payload = signing_payload(&signer, message);
		let signature = Signature {
			public,
			signatures: vec![
				KeySignature::Account(first.sign(&payload).into()),
				KeySignature::Account(second.sign(&payload).into()),
			]
			.try_into()
			.unwrap(),
		};
		assert!(!signature.verify(message, &signer));
	}

	#[test]
	fn composite_identity_matches_the_client_scale_vector() {
		let public = Public::try_from(vec![
			PublicKey::Account(MultiSigner::Ed25519(ed25519::Public::from_raw([0x11; 32]))),
			PublicKey::Account(MultiSigner::Sr25519(sr25519::Public::from_raw([0x22; 32]))),
		])
		.unwrap();
		assert_eq!(
			public.signer_id().unwrap(),
			AccountId32::new([
				0xf9, 0x39, 0x80, 0x41, 0xbc, 0xb2, 0x47, 0xd3, 0xab, 0x67, 0xe2, 0x29, 0x75, 0x0b,
				0x9c, 0x5e, 0x09, 0x6a, 0xc8, 0xc7, 0xf4, 0xc8, 0x97, 0x20, 0x21, 0x13, 0xfe, 0x28,
				0x76, 0xf9, 0x98, 0xa6
			])
		);
	}
}
