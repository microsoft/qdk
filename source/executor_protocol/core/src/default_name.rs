//! The default name of a part (a driver, an adapter, an executor) or of an
//! instruction set: what an error names it by when it does not name itself.

/// `T`'s type name without its module path or generic parameters:
/// `Simulator`, not `my_crate::sim::Simulator<Gates>`.
///
/// Composing asks it at every join (a composition keeps its parts' names
/// for its errors), so it searches by `char`. On runs of a driver on three
/// adapters,
/// composed per run, a search for `"::"` took 1.42 times the recorded
/// baseline, and the `char` search 0.99 times. A `:` appears in a type
/// path only within a `::`, so both give the same name.
#[must_use]
pub fn of<T: ?Sized>() -> &'static str {
    let full = std::any::type_name::<T>();
    let path = full.split_once('<').map_or(full, |(path, _)| path);
    path.rsplit_once(':').map_or(path, |(_, name)| name)
}

#[cfg(test)]
mod tests;
