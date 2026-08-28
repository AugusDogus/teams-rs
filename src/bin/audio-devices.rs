//! List the audio devices the client will offer (dev tool).
fn main() {
    let (inputs, outputs) = teams_client::call::media::list_devices();
    println!("host: {:?}", cpal::default_host().id());
    println!("inputs:");
    for d in inputs {
        println!("  {}  [{}]", d.name, d.id);
    }
    println!("outputs:");
    for d in outputs {
        println!("  {}  [{}]", d.name, d.id);
    }
}
