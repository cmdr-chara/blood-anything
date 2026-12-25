#![allow(dead_code)]
mod twos_complement; mod binary_shifts; mod octal_to_hexadecimal; mod subarray_sum_equals_k; mod task_assignment; mod huffman_encoding; mod anagram; mod isogram; mod pangram; mod random;
use std::collections::HashMap;
fn q(s:&str)->String{ let mut o=String::from("\""); for c in s.chars(){ match c { '"'=>o.push_str("\\\""), '\\'=>o.push_str("\\\\"), '$'=>o.push_str("\\u{24}"), '\n'=>o.push_str("\\n"), '\t'=>o.push_str("\\t"), c=>o.push(c)} } o.push('"'); o }
fn t<T>(id:&mut u32, f:impl FnOnce()->T+std::panic::UnwindSafe, body:impl FnOnce(T)->String){ *id+=1; if let Ok(v)=std::panic::catch_unwind(f){ println!("test \"delivery {id}\" {{\n{}\n}}", body(v)); } }
fn sr<E:std::fmt::Display>(call:String, r:Result<String,E>)->String{ match r { Ok(s)=>format!("    assert (try {call}).ok().unwrap_or(\"FAILED\") == {}",q(&s)), Err(e)=>format!("    match (try {call}) {{ .Ok(v) => assert false, .Err(e) => assert e.value == {} }}",q(&e.to_string())) } }
fn mp(call:String,m:HashMap<char,usize>)->String{ let mut o=format!("    let m = {call}\n    assert m.len() == {}",m.len()); for (k,v) in m { o+=&format!("\n    assert m.lookup({}u32).unwrap_or(999) == {v}",k as u32);} o }
fn main(){
 std::panic::set_hook(Box::new(|_|{}));
 let mut id=0; let i=&mut id;
 let ns=[0,1,-1,2,5,17,-17,1983,-1983,i32::MAX,i32::MIN,i32::MIN+1,-128,-129,1<<30,-(1<<30)];
 for n in ns { t(i,move||twos_complement::twos_complement(n),|r|sr(format!("twos_complement({n}i32)"),r));
  for s in [0,1,2,5,17,31,-1] {
   t(i,move||binary_shifts::logical_left_shift(n,s),|r|sr(format!("logical_left_shift({n}i32, {s}i32)"),r));
   t(i,move||binary_shifts::logical_right_shift(n,s),|r|sr(format!("logical_right_shift({n}i32, {s}i32)"),r));
   t(i,move||binary_shifts::arithmetic_left_shift(n,s),|r|sr(format!("arithmetic_left_shift({n}i32, {s}i32)"),r));
   t(i,move||binary_shifts::arithmetic_right_shift(n,s),|r|sr(format!("arithmetic_right_shift({n}i32, {s}i32)"),r)); } }
 for s in ["","  ","0","7","12","  777 ","8","65","-1","+7","1777777777777777777777","7777777777777777777777","abc","235","2671","0000"] { t(i,move||octal_to_hexadecimal::octal_to_hexadecimal(s),|r|sr(format!("octal_to_hexadecimal({})",q(s)),r)); }
 for s in ["","hello","aAbB zZ","Über é É ß","a$b\"\\\n\t","isogram","Thumbscrew Japingly","The quick brown fox jumps over the lazy dog","a1","ΑΣ","İi"] {
  t(i,move||huffman_encoding::build_frequency_map(s),|m|mp(format!("build_frequency_map({})",q(s)),m));
  t(i,move||anagram::char_count(s),|m|mp(format!("char_count({})",q(s)),m));
  t(i,move||pangram::compute_letter_counts(s),|m|mp(format!("compute_letter_counts({})",q(s)),m));
  t(i,move||isogram::count_letters(s).ok(),|m|match m { Some(m)=>mp(format!("(try count_letters({})).ok().unwrap()",q(s)),m).replace(".ok().unwrap()",".ok().unwrap_or(Map.new())"), None=>format!("    assert (try count_letters({})).ok().is_none()",q(s))});
  t(i,move||isogram::is_isogram(s).ok(),|m|format!("    assert (try is_isogram({})).ok() == {}",q(s),match m {Some(b)=>format!("Option<bool>.Some({b})"),None=>"Option<bool>.None".into()}));
 }
 for (v,k) in [(vec![],0),(vec![],3),(vec![1,1,1],2),(vec![1,2,3,-3,0,3],3),(vec![0,0,0,0],0),(vec![i32::MAX,i32::MAX,i32::MIN,1],i32::MAX),(vec![-1,-1,1],0)] { let a=v.clone(); t(i,move||subarray_sum_equals_k::subarray_sum_equals_k(&a,k),|r|format!("    let v: Vec<i32> = [{}]\n    assert subarray_sum_equals_k(v[..], {k}i32) == {r}",v.iter().map(|x|x.to_string()).collect::<Vec<_>>().join(", "))); }
 for (v,n) in [(vec![vec![1,3,4],vec![1,2,5],vec![3,4]],5),(vec![vec![1,2],vec![1,2]],2),(vec![vec![1],vec![1]],1),(vec![vec![2,3],vec![1,2,2]],4),(vec![],3),(vec![vec![],vec![1]],2),(vec![vec![0,1],vec![0,9]],3)] as [(Vec<Vec<usize>>,usize);7] { let a=v.clone(); t(i,move||task_assignment::count_task_assignments(a,n),|r|{ let s=format!("{v:?}"); format!("    let v: Vec<Vec<u64>> = {s}\n    assert count_task_assignments(move v, {n}u64) == {r}")}); }
 for s in [0u64,1,314159,u64::MAX/3] { t(i,move||{let mut p=random::PCG32::new_default(s); let v:Vec<u32>=p.iter_mut().take(5).collect(); (v,p.get_state())},|(v,st)|{ let mut o=format!("    let p = math__random__PCG32_new_default({s}u64)"); for x in v { o+=&format!("\n    assert math__random__IterMut_____next(mut p).unwrap_or(0) == {x}u32"); } o+&format!("\n    assert math__random__PCG32_get_state(p) == {st}u64")}); }
}
