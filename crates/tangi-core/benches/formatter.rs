use std::hint::black_box;
use std::time::Instant;
use tangi_core::formatter::format_with_error;

fn measure(label: &str, source: &str, iterations: u32) {
    let started = Instant::now();
    for _ in 0..iterations {
        black_box(format_with_error(black_box(source)).unwrap());
    }
    let elapsed = started.elapsed();
    println!(
        "{label}: {} bytes, {iterations} iterations, {:.1} us/file",
        source.len(),
        elapsed.as_secs_f64() * 1_000_000.0 / f64::from(iterations)
    );
}

fn main() {
    let mut changed = String::new();
    for index in 0..8 {
        changed.push_str(&format!(
            "// storage {index}\n#[class]export struct Store{index}{{private values:Array<number> = []}}\n\
             impl Store{index}{{export fn size(self):number{{self.values.length}}}}\n"
        ));
    }
    let unchanged = format_with_error(&changed).unwrap();
    assert_ne!(changed, unchanged);
    assert_eq!(format_with_error(&unchanged).unwrap(), unchanged);
    // Small fixed inputs keep this targeted probe bounded, including in debug.
    measure("unchanged", &unchanged, 100);
    measure("changed + semantic roundtrip", &changed, 100);
}
