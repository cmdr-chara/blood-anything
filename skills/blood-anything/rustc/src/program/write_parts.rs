//! Generate a private version of a verified fmt::Write::write_str. The
//! receiver has three independent places. Substitute only direct field
//! projections, excluding literals, longer names and whole-receiver uses.
use super::*;

pub(super) fn helper(f: &Function<'_>, body: &str, fields: &[String; 3]) -> Option<String> {
    let [(receiver, _), text] = f.params.as_slice() else {
        return None;
    };
    let [first, second] = f.generics.as_slice() else {
        return None;
    };
    if f.effects.mutable != BTreeSet::from([0])
        || !f.loan_operations.is_empty()
        || !f.state_methods.is_empty()
    {
        return None;
    }
    let mut params = Vec::new();
    for (i, ty) in [
        first.split(':').next()?,
        second.split(':').next()?,
        "Option<BaIoError>",
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("baPart{i}");
        if storage::mentions(body, &name) || text.0 == name {
            return None;
        }
        params.push((name, ty.to_owned()));
    }
    params.push(text.clone());
    let mut updated = String::new();
    let mut last = 0;
    let mut words = storage::words(body).into_iter();
    while let Some((at, word)) = words.next() {
        if word != receiver {
            continue;
        }
        let (start, field) = words.next()?;
        if body[..at].ends_with('.') || &body[at + word.len()..start] != "." {
            return None;
        }
        let index = fields.iter().position(|name| field == name)?;
        updated.push_str(&body[last..at]);
        updated.push_str(&params[index].0);
        last = start + field.len();
    }
    updated.push_str(&body[last..]);
    let mut effects = f.effects.clone();
    effects.mutable = (0..fields.len()).collect();
    let variant = Function {
        name: format!("baWriteParts_{}", f.name),
        params,
        effects,
        generics: f.generics.clone(),
        output: f.output.clone(),
        ..Function::default()
    };
    Some(variant.code(&updated, false, true, None, false))
}
