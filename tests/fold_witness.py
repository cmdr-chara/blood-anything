"""Blood witnesses for iterators written by hand in the tests."""


def streamed(name, item, step="BaTrait_std_iter_Iterator.next"):
    """The type keeps the default fold, which polls next."""
    return f"""
impl BaIteratorFold<{item}> for {name} {{
    fn begin(move iter: Self) -> BaFoldCursor<Self, {item}> {{ BaFoldCursor<Self, {item}> {{ source: [move iter], items: [] }} }}
    fn step(mut cursor: BaFoldCursor<Self, {item}>) -> Option<{item}> {{ {step}(mut cursor.source[0]) }}
}}
"""


def replayed(name, item, collect):
    """The type has its own fold: collect fills items in the order of that fold."""
    return f"""
impl BaIteratorFold<{item}> for {name} {{
    fn begin(move iter: Self) -> BaFoldCursor<Self, {item}> {{
        let items: Vec<{item}> = []
        {collect}
        items.reverse()
        BaFoldCursor<Self, {item}> {{ source: [], items: items }}
    }}
    fn step(mut cursor: BaFoldCursor<Self, {item}>) -> Option<{item}> {{ cursor.items.try_pop() }}
}}
"""


def folded(name, item, function, mode="move ", view=False, receiver="move "):
    """Collect through the translated fold of the type."""
    return replayed(name, item, f"items = {function}<Vec<{item}>>({receiver}iter, move items, "
        f"{{ (move out: Vec<{item}>, {'' if view else mode}x: {item}) -> Vec<{item}> => {{ out.push({'x.clone()' if view else 'move x'})\n out }} }})")
