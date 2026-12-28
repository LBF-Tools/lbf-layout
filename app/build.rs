fn main() {
    lbf_build::Resources {
        product: "LBF Layout",
        description: "LBF Layout — restores window positions when monitors change",
        icon: Some("res/app.ico"),
        manifest: true,
    }
    .compile();
}
