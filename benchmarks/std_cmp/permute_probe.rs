pub fn permute(mut nums: Vec<isize>) -> Vec<Vec<isize>> {
    let mut permutations = Vec::new();
    let mut current = Vec::new();
    let mut used = vec![false; nums.len()];

    nums.sort();
    generate(&nums, &mut current, &mut used, &mut permutations);

    permutations
}

fn generate(
    nums: &[isize],
    current: &mut Vec<isize>,
    used: &mut Vec<bool>,
    permutations: &mut Vec<Vec<isize>>,
) {
    if current.len() == nums.len() {
        permutations.push(current.clone());
        return;
    }

    for idx in 0..nums.len() {
        if used[idx] {
            continue;
        }

        if idx > 0 && nums[idx] == nums[idx - 1] && !used[idx - 1] {
            continue;
        }

        current.push(nums[idx]);
        used[idx] = true;

        generate(nums, current, used, permutations);

        current.pop();
        used[idx] = false;
    }
}

pub fn permute_check(seed: u64) -> u64 {
    let len = (seed % 4 + 3) as usize;
    let mut nums = Vec::new();
    let mut x = seed | 1;
    for _ in 0..len {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        nums.push(((x >> 33) % 5) as isize);
    }
    let result = permute(nums);
    let mut total = result.len() as u64;
    for (i, perm) in result.iter().enumerate() {
        for (j, &v) in perm.iter().enumerate() {
            total = total.wrapping_mul(31).wrapping_add(v as u64).wrapping_add((i + j) as u64);
        }
    }
    total
}
