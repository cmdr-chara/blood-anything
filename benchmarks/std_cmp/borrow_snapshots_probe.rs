//! Verbatim extraction of shared-borrow snapshot bodies unlocked in Rust,
//! itertools, serde_json and image. Numeric wrappers are scaffolding.

pub mod graphsnap {
    use std::collections::HashMap;

    // ---- Rust/src/data_structures/graph.rs (verbatim target methods) ----
    #[derive(Debug, Clone)]
    pub struct NodeNotInGraph;

    pub struct DirectedGraph {
        adjacency_table: HashMap<String, Vec<(String, i32)>>,
    }

    pub trait Graph {
        fn new() -> Self;
        fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>>;
        fn adjacency_table(&self) -> &HashMap<String, Vec<(String, i32)>>;

        fn neighbours(&self, node: &str) -> Result<&Vec<(String, i32)>, NodeNotInGraph> {
            match self.adjacency_table().get(node) {
                None => Err(NodeNotInGraph),
                Some(i) => Ok(i),
            }
        }

        fn contains(&self, node: &str) -> bool {
            self.adjacency_table().get(node).is_some()
        }
    }

    impl Graph for DirectedGraph {
        fn new() -> DirectedGraph {
            DirectedGraph {
                adjacency_table: HashMap::new(),
            }
        }
        fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>> {
            &mut self.adjacency_table
        }
        fn adjacency_table(&self) -> &HashMap<String, Vec<(String, i32)>> {
            &self.adjacency_table
        }
    }

    pub fn probe(seed: u64) -> u64 {
        let mut graph = DirectedGraph::new();
        graph.adjacency_table.insert(
            "a".to_string(),
            vec![
                ("b".to_string(), (seed % 7) as i32),
                ("c".to_string(), (seed % 11) as i32),
            ],
        );
        graph.adjacency_table.insert("z".to_string(), Vec::new());
        let key = if seed % 3 == 0 {
            "a"
        } else if seed % 3 == 1 {
            "z"
        } else {
            "missing"
        };
        let mut out = graph.contains(key) as u64;
        out = out * 10 + graph.contains("a") as u64;
        match graph.neighbours(key) {
            Ok(ns) => {
                out += 100;
                for (name, weight) in ns {
                    out += name.len() as u64 + (*weight).rem_euclid(20) as u64;
                }
            }
            Err(_) => out += 900,
        }
        out
    }
}

pub mod bstsnap {
    use std::cmp::Ordering;

    // ---- Rust/src/data_structures/binary_search_tree.rs (verbatim target methods) ----
    pub struct BinarySearchTree {
        value: Option<i32>,
        left: Option<Box<BinarySearchTree>>,
        right: Option<Box<BinarySearchTree>>,
    }

    impl BinarySearchTree {
        pub fn new() -> BinarySearchTree {
            BinarySearchTree {
                value: None,
                left: None,
                right: None,
            }
        }

        pub fn search(&self, value: &i32) -> bool {
            match &self.value {
                Some(key) => {
                    match key.cmp(value) {
                        Ordering::Equal => {
                            // key == value
                            true
                        }
                        Ordering::Greater => {
                            // key > value
                            match &self.left {
                                Some(node) => node.search(value),
                                None => false,
                            }
                        }
                        Ordering::Less => {
                            // key < value
                            match &self.right {
                                Some(node) => node.search(value),
                                None => false,
                            }
                        }
                    }
                }
                None => false,
            }
        }

        pub fn floor(&self, value: &i32) -> Option<&i32> {
            match &self.value {
                Some(key) => {
                    match key.cmp(value) {
                        Ordering::Greater => {
                            // key > value
                            match &self.left {
                                Some(node) => node.floor(value),
                                None => None,
                            }
                        }
                        Ordering::Less => {
                            // key < value
                            match &self.right {
                                Some(node) => {
                                    let val = node.floor(value);
                                    match val {
                                        Some(_) => val,
                                        None => Some(key),
                                    }
                                }
                                None => Some(key),
                            }
                        }
                        Ordering::Equal => Some(key),
                    }
                }
                None => None,
            }
        }

        pub fn ceil(&self, value: &i32) -> Option<&i32> {
            match &self.value {
                Some(key) => {
                    match key.cmp(value) {
                        Ordering::Less => {
                            // key < value
                            match &self.right {
                                Some(node) => node.ceil(value),
                                None => None,
                            }
                        }
                        Ordering::Greater => {
                            // key > value
                            match &self.left {
                                Some(node) => {
                                    let val = node.ceil(value);
                                    match val {
                                        Some(_) => val,
                                        None => Some(key),
                                    }
                                }
                                None => Some(key),
                            }
                        }
                        Ordering::Equal => {
                            // key == value
                            Some(key)
                        }
                    }
                }
                None => None,
            }
        }
    }

    fn leaf(value: i32) -> BinarySearchTree {
        BinarySearchTree {
            value: Some(value),
            left: None,
            right: None,
        }
    }

    fn sample() -> BinarySearchTree {
        BinarySearchTree {
            value: Some(8),
            left: Some(Box::new(BinarySearchTree {
                value: Some(3),
                left: Some(Box::new(leaf(1))),
                right: Some(Box::new(leaf(6))),
            })),
            right: Some(Box::new(leaf(10))),
        }
    }

    pub fn probe(seed: u64) -> u64 {
        let tree = sample();
        let needle = (seed % 12) as i32;
        let mut out = if tree.search(&needle) { 1 } else { 0 };
        if let Some(value) = tree.floor(&needle) {
            out += 100 + *value as u64;
        } else {
            out += 900;
        }
        if let Some(value) = tree.ceil(&needle) {
            out += 1_000 + 10 * *value as u64;
        } else {
            out += 9_000;
        }
        let empty: BinarySearchTree = BinarySearchTree::new();
        out + if empty.search(&needle) { 10_000 } else { 0 }
    }
}

pub mod ternarysnap {
    use std::cmp::Ordering;

    // ---- Rust/src/searching/ternary_search.rs (verbatim) ----
    pub fn ternary_search<T: Ord>(item: &T, arr: &[T]) -> Option<usize> {
        if arr.is_empty() {
            return None;
        }

        let is_asc = is_asc_arr(arr);
        let mut left = 0;
        let mut right = arr.len() - 1;

        while left <= right {
            if match_compare(item, arr, &mut left, &mut right, is_asc) {
                return Some(left);
            }
        }

        None
    }

    fn match_compare<T: Ord>(
        item: &T,
        arr: &[T],
        left: &mut usize,
        right: &mut usize,
        is_asc: bool,
    ) -> bool {
        let first_mid = *left + (*right - *left) / 3;
        let second_mid = *right - (*right - *left) / 3;

        // Handling the edge case where the search narrows down to a single element
        if first_mid == second_mid && first_mid == *left {
            return match &arr[*left] {
                x if x == item => true,
                _ => {
                    *left += 1;
                    false
                }
            };
        }

        let cmp_first_mid = item.cmp(&arr[first_mid]);
        let cmp_second_mid = item.cmp(&arr[second_mid]);

        match (is_asc, cmp_first_mid, cmp_second_mid) {
            // If the item matches either midpoint, it returns the index
            (_, Ordering::Equal, _) => {
                *left = first_mid;
                return true;
            }
            (_, _, Ordering::Equal) => {
                *left = second_mid;
                return true;
            }
            // If the item is smaller than the element at first_mid (in ascending order)
            // or greater than it (in descending order), it narrows the search to the first third.
            (true, Ordering::Less, _) | (false, Ordering::Greater, _) => {
                *right = first_mid.saturating_sub(1)
            }
            // If the item is greater than the element at second_mid (in ascending order)
            // or smaller than it (in descending order), it narrows the search to the last third.
            (true, _, Ordering::Greater) | (false, _, Ordering::Less) => *left = second_mid + 1,
            // Otherwise, it searches the middle third.
            (_, _, _) => {
                *left = first_mid + 1;
                *right = second_mid - 1;
            }
        }

        false
    }

    fn is_asc_arr<T: Ord>(arr: &[T]) -> bool {
        arr.len() > 1 && arr[0] < arr[arr.len() - 1]
    }

    pub fn probe(seed: u64) -> u64 {
        let needle = (seed % 11) as i32;
        let asc = [0, 1, 2, 4, 7, 9];
        let desc = [9, 7, 4, 2, 1, 0];
        let empty: [i32; 0] = [];
        let a = ternary_search(&needle, &asc).map_or(100, |x| x as u64);
        let d = ternary_search(&needle, &desc).map_or(100, |x| x as u64);
        let e = ternary_search(&needle, &empty).map_or(100, |x| x as u64);
        a + 1_000 * d + 10_000 * e
    }
}

pub mod minoptsnap {
    // ---- Rust/src/sorting/tournament_sort.rs (verbatim target body) ----
    fn min_opt<T>(a: &Option<T>, b: &Option<T>) -> Option<T>
    where
        T: Ord + Clone,
    {
        match (a, b) {
            (Some(x), Some(y)) => Some(if x <= y { x.clone() } else { y.clone() }),
            (Some(x), None) => Some(x.clone()),
            (None, Some(y)) => Some(y.clone()),
            (None, None) => None,
        }
    }

    pub fn probe(seed: u64) -> u64 {
        let x = (seed % 9) as i32;
        let y = ((seed / 3) % 9) as i32;
        let cases = [
            (Some(x), Some(y)),
            (Some(x), None),
            (None, Some(y)),
            (None, None),
        ];
        let mut out = 0;
        for (a, b) in cases {
            out = out * 100 + min_opt(&a, &b).map_or(99, |v| (v + 10) as u64);
        }
        out
    }
}

pub mod eitheror {
    // ---- itertools/src/either_or_both.rs (verbatim target methods and dependencies) ----
    use crate::eitheror::EitherOrBoth::*;

    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub enum EitherOrBoth<A, B = A> {
        Both(A, B),
        Left(A),
        Right(B),
    }

    impl<A, B> EitherOrBoth<A, B> {
        pub fn has_left(&self) -> bool {
            self.as_ref().left().is_some()
        }

        pub fn has_right(&self) -> bool {
            self.as_ref().right().is_some()
        }

        pub fn is_both(&self) -> bool {
            self.as_ref().both().is_some()
        }

        pub fn left(self) -> Option<A> {
            match self {
                Left(left) | Both(left, _) => Some(left),
                _ => None,
            }
        }

        pub fn right(self) -> Option<B> {
            match self {
                Right(right) | Both(_, right) => Some(right),
                _ => None,
            }
        }

        pub fn both(self) -> Option<(A, B)> {
            match self {
                Both(a, b) => Some((a, b)),
                _ => None,
            }
        }

        pub fn as_ref(&self) -> EitherOrBoth<&A, &B> {
            match *self {
                Left(ref left) => Left(left),
                Right(ref right) => Right(right),
                Both(ref left, ref right) => Both(left, right),
            }
        }
    }

    pub fn probe(seed: u64) -> u64 {
        let l = (seed % 13) as i32;
        let r = (seed % 17) as u32;
        let item = match seed % 3 {
            0 => EitherOrBoth::Left(l),
            1 => EitherOrBoth::Right(r),
            _ => EitherOrBoth::Both(l, r),
        };
        let borrowed = item.as_ref();
        let mut out =
            item.has_left() as u64 + 10 * item.has_right() as u64 + 100 * item.is_both() as u64;
        if let Some(x) = borrowed.left() {
            out += 1_000 + (*x).rem_euclid(50) as u64;
        }
        if let Some(y) = borrowed.right() {
            out += 10_000 + *y as u64;
        }
        out
    }
}

pub mod imagesnap {
    // ---- image/src/io/format.rs enum shape and verbatim target method ----
    #[derive(Clone, Copy)]
    pub enum ImageFormat {
        Png,
        Jpeg,
        Gif,
        WebP,
        Pnm,
        Tiff,
        Tga,
        Bmp,
        Ico,
        Hdr,
        OpenExr,
        Farbfeld,
        Avif,
        Qoi,
    }

    #[derive(Clone, Copy)]
    pub enum MimeChoice {
        PngLower,
        PngUpper,
        JpegMixed,
        Targa,
        Icon,
        Pnm,
        Qoi,
        Unknown,
        Empty,
    }

    #[derive(Clone, Copy)]
    pub struct MimeText(MimeChoice);

    impl AsRef<str> for MimeText {
        fn as_ref(&self) -> &str {
            match self.0 {
                MimeChoice::PngLower => "image/png",
                MimeChoice::PngUpper => "IMAGE/PNG",
                MimeChoice::JpegMixed => "Image/Jpeg",
                MimeChoice::Targa => "image/x-targa",
                MimeChoice::Icon => "image/vnd.microsoft.icon",
                MimeChoice::Pnm => "image/x-portable-pixmap",
                MimeChoice::Qoi => "image/qoi",
                MimeChoice::Unknown => "image/jheic",
                MimeChoice::Empty => "",
            }
        }
    }

    impl ImageFormat {
        #[must_use]
        pub fn extensions_str(self) -> &'static [&'static str] {
            // NOTE: when updating this, also update from_extension()
            match self {
                ImageFormat::Png => &["png"],
                ImageFormat::Jpeg => &["jpg", "jpeg"],
                ImageFormat::Gif => &["gif"],
                ImageFormat::WebP => &["webp"],
                ImageFormat::Pnm => &["pbm", "pam", "ppm", "pgm", "pnm"],
                ImageFormat::Tiff => &["tiff", "tif"],
                ImageFormat::Tga => &["tga"],
                ImageFormat::Bmp => &["bmp"],
                ImageFormat::Ico => &["ico"],
                ImageFormat::Hdr => &["hdr"],
                ImageFormat::OpenExr => &["exr"],
                ImageFormat::Farbfeld => &["ff"],
                // According to: https://aomediacodec.github.io/av1-avif/#mime-registration
                ImageFormat::Avif => &["avif"],
                ImageFormat::Qoi => &["qoi"],
            }
        }
        pub fn from_mime_type<M>(mime_type: M) -> Option<Self>
        where
            M: AsRef<str>,
        {
            // NOTE: MIME type and subtype are case-insensitive, so normalize before matching.
            let mime_type = mime_type.as_ref().to_ascii_lowercase();
            match mime_type.as_str() {
                "image/avif" => Some(ImageFormat::Avif),
                "image/jpeg" => Some(ImageFormat::Jpeg),
                "image/png" => Some(ImageFormat::Png),
                "image/gif" => Some(ImageFormat::Gif),
                "image/webp" => Some(ImageFormat::WebP),
                "image/tiff" => Some(ImageFormat::Tiff),
                "image/x-targa" | "image/x-tga" => Some(ImageFormat::Tga),
                "image/bmp" => Some(ImageFormat::Bmp),
                "image/x-icon" | "image/vnd.microsoft.icon" => Some(ImageFormat::Ico),
                "image/vnd.radiance" => Some(ImageFormat::Hdr),
                "image/x-exr" => Some(ImageFormat::OpenExr),
                "image/x-portable-bitmap"
                | "image/x-portable-graymap"
                | "image/x-portable-pixmap"
                | "image/x-portable-anymap" => Some(ImageFormat::Pnm),
                "image/x-farbfeld" => Some(ImageFormat::Farbfeld),
                "image/qoi" => Some(ImageFormat::Qoi),
                _ => None,
            }
        }
    }

    pub fn probe(seed: u64) -> u64 {
        let formats = [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
            ImageFormat::Pnm,
            ImageFormat::Tiff,
            ImageFormat::Tga,
            ImageFormat::Bmp,
            ImageFormat::Ico,
            ImageFormat::Hdr,
            ImageFormat::OpenExr,
            ImageFormat::Farbfeld,
            ImageFormat::Avif,
            ImageFormat::Qoi,
        ];
        let format = formats[(seed % formats.len() as u64) as usize];
        let mut out = 0;
        for ext in format.extensions_str() {
            out = out * 31 + ext.len() as u64 + ext.as_bytes()[0] as u64;
        }
        out + 1_000 * format.extensions_str().len() as u64
    }

    pub fn mime_probe(seed: u64) -> u64 {
        let inputs = [
            MimeChoice::PngLower,
            MimeChoice::PngUpper,
            MimeChoice::JpegMixed,
            MimeChoice::Targa,
            MimeChoice::Icon,
            MimeChoice::Pnm,
            MimeChoice::Qoi,
            MimeChoice::Unknown,
            MimeChoice::Empty,
        ];
        let input = inputs[(seed % inputs.len() as u64) as usize];
        match ImageFormat::from_mime_type(MimeText(input)) {
            Some(ImageFormat::Png) => 10,
            Some(ImageFormat::Jpeg) => 20,
            Some(ImageFormat::Gif) => 30,
            Some(ImageFormat::WebP) => 40,
            Some(ImageFormat::Pnm) => 50,
            Some(ImageFormat::Tiff) => 60,
            Some(ImageFormat::Tga) => 70,
            Some(ImageFormat::Bmp) => 80,
            Some(ImageFormat::Ico) => 90,
            Some(ImageFormat::Hdr) => 100,
            Some(ImageFormat::OpenExr) => 110,
            Some(ImageFormat::Farbfeld) => 120,
            Some(ImageFormat::Avif) => 130,
            Some(ImageFormat::Qoi) => 140,
            None => match input {
                MimeChoice::Unknown => 200,
                MimeChoice::Empty => 0,
                _ => 300,
            },
        }
    }
}

pub mod bwtsnap {
    // ---- Rust/src/string/burrows_wheeler_transform.rs verbatim target body ----
    #[derive(Clone, Copy)]
    pub enum TextChoice {
        Empty,
        A,
        Carrot,
        Algorithms,
        Banana,
        Zyxwv,
        Ab,
    }

    #[derive(Clone, Copy)]
    pub struct Text(pub TextChoice);

    impl AsRef<str> for Text {
        fn as_ref(&self) -> &str {
            match self.0 {
                TextChoice::Empty => "",
                TextChoice::A => "a",
                TextChoice::Carrot => "CTRRAO",
                TextChoice::Algorithms => "EHLTTRAHGOMSI",
                TextChoice::Banana => "banana",
                TextChoice::Zyxwv => "zyxwv",
                TextChoice::Ab => "ab",
            }
        }
    }

    pub fn inv_burrows_wheeler_transform<T: AsRef<str>>(input: (T, usize)) -> String {
        let len = input.0.as_ref().len();
        let mut table = Vec::<(usize, char)>::with_capacity(len);
        for i in 0..len {
            table.push((i, input.0.as_ref().chars().nth(i).unwrap()));
        }

        table.sort_by_key(|a| a.1);

        let mut decoded = String::new();
        let mut idx = input.1;
        for _ in 0..len {
            decoded.push(table[idx].1);
            idx = table[idx].0;
        }

        decoded
    }

    pub fn probe(seed: u64) -> u64 {
        let cases: [(TextChoice, usize); 7] = [
            (TextChoice::Empty, 0),
            (TextChoice::A, 0),
            (TextChoice::Carrot, 1),
            (TextChoice::Algorithms, 11),
            (TextChoice::Banana, 3),
            (TextChoice::Zyxwv, 4),
            (TextChoice::Ab, 1),
        ];
        let (text, index) = cases[(seed % cases.len() as u64) as usize];
        let decoded = inv_burrows_wheeler_transform((Text(text), index));
        decoded
            .chars()
            .fold(decoded.len() as u64 * 1_000, |acc, ch| acc + ch as u64)
    }
}

pub mod jsonsnap {
    use std::marker::PhantomData;
    use std::ops::Deref;

    // ---- serde_json/src/value/index.rs and value/mod.rs target bodies ----
    pub enum Value {
        Null,
        Bool(bool),
        Number(u64),
        Array(Vec<Value>),
        Object(JsonMap),
    }

    pub struct JsonMap {
        map: Vec<(String, Value)>,
    }

    impl JsonMap {
        fn get(&self, key: &str) -> Option<&Value> {
            let mut i = 0;
            while i < self.map.len() {
                if self.map[i].0 == key {
                    return Some(&self.map[i].1);
                }
                i += 1;
            }
            None
        }
    }

    impl Value {
        pub fn get<I: Index>(&self, index: I) -> Option<&Value> {
            index.index_into(self)
        }
    }

    mod private {
        pub trait Sealed {}
        impl Sealed for usize {}
        impl Sealed for str {}
        impl Sealed for String {}
        impl<T> Sealed for &T where T: ?Sized + Sealed {}
    }

    pub trait Index: private::Sealed {
        fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value>;
    }

    impl Index for usize {
        fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> {
            match v {
                Value::Array(vec) => vec.get(*self),
                _ => None,
            }
        }
    }

    impl Index for str {
        fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> {
            match v {
                Value::Object(map) => map.get(self),
                _ => None,
            }
        }
    }

    impl Index for String {
        fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> {
            self[..].index_into(v)
        }
    }

    impl<T> Index for &T
    where
        T: ?Sized + Index,
    {
        fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> {
            (**self).index_into(v)
        }
    }

    fn weight(value: &Value) -> u64 {
        match value {
            Value::Null => 1,
            Value::Bool(x) => 2 + *x as u64,
            Value::Number(x) => 10 + x,
            Value::Array(xs) => 100 + xs.len() as u64,
            Value::Object(map) => 1_000 + map.map.len() as u64,
        }
    }

    pub fn value_probe(seed: u64) -> u64 {
        let array = Value::Array(vec![Value::Null, Value::Number(seed % 23)]);
        let index = (seed % 3) as usize;
        let direct = match array.get(index) {
            Some(value) => weight(value),
            None => 7,
        };
        let indirect = match array.get(&index) {
            Some(value) => weight(value),
            None => 8,
        };
        direct + 10_000 * indirect
    }

    // ---- serde_json/src/read.rs Reference::deref (verbatim target impl) ----
    pub enum Reference<'b, 'c, T>
    where
        T: ?Sized + 'static,
    {
        Borrowed(&'b T),
        Copied(&'c T),
    }

    impl<'b, 'c, T> Deref for Reference<'b, 'c, T>
    where
        T: ?Sized + 'static,
    {
        type Target = T;

        fn deref(&self) -> &Self::Target {
            match *self {
                Reference::Borrowed(b) => b,
                Reference::Copied(c) => c,
            }
        }
    }

    pub fn reference_probe(seed: u64) -> u64 {
        let a = (seed % 29) as u64;
        let b = (seed % 31) as u64;
        let borrowed = Reference::Borrowed(&a);
        let copied = Reference::Copied(&b);
        *borrowed.deref() + 100 * *copied.deref()
    }

    // ---- serde_json/src/de.rs StreamDeserializer target methods (verbatim) ----
    #[derive(Clone, Copy)]
    pub enum ErrorCode {
        EofWhileParsingValue,
        TrailingCharacters,
    }

    pub struct Error {
        code: ErrorCode,
        line: usize,
        column: usize,
    }

    impl Error {
        fn syntax(code: ErrorCode, line: usize, column: usize) -> Self {
            Error { code, line, column }
        }
    }

    pub type Result<T> = std::result::Result<T, Error>;

    macro_rules! tri {
        ($e:expr) => {
            match $e {
                Result::Ok(val) => val,
                Result::Err(err) => return Result::Err(err),
            }
        };
    }

    pub struct Position {
        pub line: usize,
        pub column: usize,
    }

    pub trait Read<'de> {
        fn byte_offset(&self) -> usize;
        fn peek(&mut self) -> Result<Option<u8>>;
        fn peek_position(&self) -> Position;
    }

    pub struct SliceRead {
        data: Vec<u8>,
        index: usize,
    }

    impl SliceRead {
        pub fn new(data: Vec<u8>) -> Self {
            SliceRead { data, index: 0 }
        }
    }

    impl<'de> Read<'de> for SliceRead {
        fn byte_offset(&self) -> usize {
            self.index
        }

        fn peek(&mut self) -> Result<Option<u8>> {
            Ok(self.data.get(self.index).copied())
        }

        fn peek_position(&self) -> Position {
            Position {
                line: 1,
                column: self.index + 1,
            }
        }
    }

    pub struct Deserializer<R> {
        read: R,
    }

    impl<R> Deserializer<R> {
        pub fn new(read: R) -> Self {
            Deserializer { read }
        }
    }

    impl<'de, R> Deserializer<R>
    where
        R: Read<'de>,
    {
        fn peek(&mut self) -> Result<Option<u8>> {
            self.read.peek()
        }

        pub fn into_iter<T>(self) -> StreamDeserializer<'de, R, T>
        where
            T: de::Deserialize<'de>,
        {
            // This cannot be an implementation of std::iter::IntoIterator because
            // we need the caller to choose what T is.
            let offset = self.read.byte_offset();
            StreamDeserializer {
                de: self,
                offset,
                failed: false,
                output: PhantomData,
                lifetime: PhantomData,
            }
        }
    }

    pub mod de {
        pub trait Deserialize<'de> {}
    }

    impl<'de> de::Deserialize<'de> for u64 {}

    pub struct StreamDeserializer<'de, R, T> {
        de: Deserializer<R>,
        offset: usize,
        failed: bool,
        output: PhantomData<T>,
        lifetime: PhantomData<&'de ()>,
    }

    impl<'de, R, T> StreamDeserializer<'de, R, T>
    where
        R: Read<'de>,
        T: de::Deserialize<'de>,
    {
        pub fn new(read: R) -> Self {
            let offset = read.byte_offset();
            StreamDeserializer {
                de: Deserializer::new(read),
                offset,
                failed: false,
                output: PhantomData,
                lifetime: PhantomData,
            }
        }

        pub fn byte_offset(&self) -> usize {
            self.offset
        }

        fn peek_end_of_value(&mut self) -> Result<()> {
            match tri!(self.de.peek()) {
                Some(
                    b' ' | b'\n' | b'\t' | b'\r' | b'"' | b'[' | b']' | b'{' | b'}' | b',' | b':',
                )
                | None => Ok(()),
                Some(_) => {
                    let position = self.de.read.peek_position();
                    Err(Error::syntax(
                        ErrorCode::TrailingCharacters,
                        position.line,
                        position.column,
                    ))
                }
            }
        }
    }

    pub fn stream_probe(seed: u64) -> u64 {
        let marker = match seed % 7 {
            0 => b' ',
            1 => b'\n',
            2 => b'"',
            3 => b'{',
            4 => b',',
            5 => b'x',
            _ => 0,
        };
        let data = if marker == 0 { vec![] } else { vec![marker, 7] };
        let mut stream: StreamDeserializer<'_, SliceRead, u64> =
            StreamDeserializer::new(SliceRead::new(data.clone()));
        let de = Deserializer::new(SliceRead::new(data));
        let stream2: StreamDeserializer<'_, SliceRead, u64> = de.into_iter();
        let initial = stream.byte_offset() as u64 + 1_000_000 * stream2.byte_offset() as u64;
        match stream.peek_end_of_value() {
            Ok(()) => 10_000 + initial,
            Err(error) => {
                let code = match error.code {
                    ErrorCode::TrailingCharacters => 2,
                    ErrorCode::EofWhileParsingValue => 1,
                };
                100_000 + code * 1_000 + error.line as u64 * 100 + error.column as u64
            }
        }
    }
}

pub fn graph_snapshot_probe(seed: u64) -> u64 {
    graphsnap::probe(seed)
}

pub fn bst_snapshot_probe(seed: u64) -> u64 {
    bstsnap::probe(seed)
}

pub fn ternary_snapshot_probe(seed: u64) -> u64 {
    ternarysnap::probe(seed)
}

pub fn minopt_snapshot_probe(seed: u64) -> u64 {
    minoptsnap::probe(seed)
}

pub fn eitheror_snapshot_probe(seed: u64) -> u64 {
    eitheror::probe(seed)
}

pub fn image_extensions_probe(seed: u64) -> u64 {
    imagesnap::probe(seed)
}

pub fn image_mime_probe(seed: u64) -> u64 {
    imagesnap::mime_probe(seed)
}

// The Rust body panics when the inverse index starts outside the table; this
// zero-argument oracle is kept out of bitwise sampling and compared as a trap.
pub fn bwt_invalid_index_probe() {
    let _ = bwtsnap::inv_burrows_wheeler_transform((bwtsnap::Text(bwtsnap::TextChoice::Ab), 10));
}

pub fn bwt_probe(seed: u64) -> u64 {
    bwtsnap::probe(seed)
}

pub fn json_value_index_probe(seed: u64) -> u64 {
    jsonsnap::value_probe(seed)
}

pub fn json_reference_probe(seed: u64) -> u64 {
    jsonsnap::reference_probe(seed)
}

pub fn json_stream_probe(seed: u64) -> u64 {
    jsonsnap::stream_probe(seed)
}
