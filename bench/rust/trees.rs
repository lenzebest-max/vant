struct Tree { left: Option<Box<Tree>>, right: Option<Box<Tree>> }
fn build(depth: u32) -> Tree { if depth == 0 { Tree { left: None, right: None } } else { Tree { left: Some(Box::new(build(depth - 1))), right: Some(Box::new(build(depth - 1))) } } }
impl Tree { fn count(&self) -> i64 { 1 + self.left.as_ref().map_or(0, |l| l.count()) + self.right.as_ref().map_or(0, |r| r.count()) } }
fn main() {
    let max = 18;
    println!("stretch {}", build(max + 1).count());
    let long = build(max);
    for d in (4..19).step_by(2) {
        let times = 1 << (max - d + 4);
        let mut total = 0;
        for _ in 0..times { total += build(d).count() }
        println!("{times} trees of depth {d}: {total}");
    }
    println!("long {}", long.count());
}
