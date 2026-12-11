//! What an Ed25519 key writes, byte for byte, as it was before signatures went through
//! the seam (0006 A38): a signed note, a verifier's text form, a signed checkpoint, and
//! the `signature` maps of a client and of an instance. The expected values were printed
//! by the code before the change.

#![cfg(feature = "ed25519")]

use ed25519_dalek::SigningKey;
use scatter_integrity::attest::{client_signature, instance_signature};
use scatter_integrity::checkpoint::Checkpoint;
use scatter_integrity::note::NoteSigner;
use scatter_log::cbor;
use scatter_log::hash::hex;

#[test]
fn ed25519_writes_what_it_wrote() {
    let key = SigningKey::from_bytes(&[1; 32]);
    let signer = NoteSigner::new("example.org/log/local", key.clone()).expect("a name");
    let note = signer
        .sign("example.org/log/local\n42\nAAAA\n")
        .expect("a text");
    assert_eq!(
        note.to_text(),
        "example.org/log/local\n42\nAAAA\n\n\u{2014} example.org/log/local \
         rfQxj7EdKlS4YlF1QFyRcfg0mMLdJJS1iv4imFYlDhmARxi239WqQeTc0N3o9dsMSSipRMTwEwg2gLDAmzPv5itbugM=\n"
    );
    assert_eq!(
        signer.verifier().to_text(),
        "example.org/log/local+adf4318f+AYqI4910CfGV/VLbLTy6XXLKZwm/HZQSG/N0iAG0D29c"
    );
    let checkpoint = Checkpoint {
        origin: "example.org/log/local".into(),
        size: 7,
        root: [3; 32],
    };
    assert_eq!(
        checkpoint.sign(&key).expect("signs").to_text(),
        "example.org/log/local\n7\nAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=\n\n\u{2014} example.org/log/local \
         rfQxj8V5rWXJajPyGPDktMGTpquX3iMdRgIJD3N6iR9T4YExT3pA2+tT5DKgS+GC6VHSYid/pRfYfa069ys3T4no+ww=\n"
    );
    let client = client_signature(&key, "kid", b"content", b"comment");
    assert_eq!(
        hex(&cbor::encode(&client).expect("encodes")),
        "a363616c676765643235353139636b6579636b6964637369675840299d4ca813bd02f55428a21a6a952f33\
         ae84c7ee36afc1297b66f923906fb89f4388e6c4e1220f22ea5bc25d28f6d430a03e78460912e8765dc6d5\
         6e01721d08"
    );
    let instance = instance_signature(&key, "kid", b"content", b"comment", b"authority");
    assert_eq!(
        hex(&cbor::encode(&instance).expect("encodes")),
        "a363616c676765643235353139636b6579636b6964637369675840ede4aff274a13778d5b3f051008e846a\
         682ae15fcb4803112fc53b8f51a46f096ad8b25fe5e310344414c7786cf97bcaabf15f723bff7aa8854559\
         dba0f29f08"
    );
}
