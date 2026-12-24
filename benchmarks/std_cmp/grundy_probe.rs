pub fn calculate_grundy_number(
    position: i64,
    grundy_numbers: &mut [i64],
    possible_moves: &[i64],
) -> i64 {
    // Check if we've already calculated the Grundy number for this position.
    if grundy_numbers[position as usize] != -1 {
        return grundy_numbers[position as usize];
    }

    // Base case: terminal state
    if position == 0 {
        grundy_numbers[0] = 0;
        return 0;
    }

    // Calculate Grundy values for possible next states.
    let mut next_state_grundy_values: Vec<i64> = vec![];
    for move_size in possible_moves.iter() {
        if position - move_size >= 0 {
            next_state_grundy_values.push(calculate_grundy_number(
                position - move_size,
                grundy_numbers,
                possible_moves,
            ));
        }
    }

    // Sort the Grundy values and find the minimum excludant.
    next_state_grundy_values.sort_unstable();
    let mut mex: i64 = 0;
    for grundy_value in next_state_grundy_values.iter() {
        if *grundy_value != mex {
            break;
        }
        mex += 1;
    }

    // Store the calculated Grundy number and return it.
    grundy_numbers[position as usize] = mex;
    mex
}

pub fn grundy_check(seed: u64) -> u64 {
    let position = (seed % 20 + 5) as i64;
    let mut grundy_numbers = vec![-1i64; 30];
    let possible_moves = [1i64, 3, 4];
    let result = calculate_grundy_number(position, &mut grundy_numbers, &possible_moves);
    let mut total = result as u64;
    for (i, &g) in grundy_numbers.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(g as u64).wrapping_add(i as u64);
    }
    total
}
