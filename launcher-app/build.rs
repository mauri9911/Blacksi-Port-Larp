// Ícono del .exe (Explorador, barra de tareas, accesos directos).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.compile().expect("no pude incrustar el ícono");
}
