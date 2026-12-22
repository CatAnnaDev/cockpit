pub trait Signer: Send + Sync {
    fn sign(&self, payload: Vec<u8>) -> Vec<u8>;
}

pub struct NoSignature;

impl Signer for NoSignature {
    fn sign(&self, payload: Vec<u8>) -> Vec<u8> {
        payload
    }
}
