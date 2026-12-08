// Public synthetic AWS-LC/OpenSSL vectors. See test_vectors/provenance.json.
pub const MESSAGE_HEX: &str = include_str!("test_vectors/message.hex");
pub const ML_PUBLIC_HEX: &str = include_str!("test_vectors/ml_dsa87_public.hex");
pub const ML_SIGNATURE_HEX: &str = include_str!("test_vectors/ml_dsa87_signature.hex");
pub const SLH_PUBLIC_HEX: &str = include_str!("test_vectors/slh_dsa_sha2_256s_public.hex");
pub const SLH_SIGNATURE_HEX: &str = include_str!("test_vectors/slh_dsa_sha2_256s_signature.hex");
