#[cfg(all(feature = "renderer-software", feature = "renderer-femtovg"))]
compile_error!("Enable only one of renderer-software or renderer-femtovg");

#[cfg(not(any(feature = "renderer-software", feature = "renderer-femtovg")))]
compile_error!("Enable either renderer-software or renderer-femtovg");

pub mod model;
pub mod process;
