// Test-only accessors appended to the isolated copy of pz-world's
// `isoregion/data.rs`; they expose private constructor state without changing
// the copied implementation.

impl DataRoot {
    pub fn oracle_add_cell(&mut self, cell_id: i32) {
        self.add_cell(cell_id)
    }
    pub fn oracle_cell_order(&self) -> Vec<i32> {
        self.cell_order.clone()
    }
    pub fn oracle_cell_map_len(&self) -> usize {
        self.cell_map.len()
    }
    pub fn oracle_chunks_len(&self) -> usize {
        self.chunks.len()
    }
    pub fn oracle_cell_state(&self, cell_id: i32) -> Option<(usize, Vec<i32>, usize)> {
        self.cell_map.get(&cell_id).map(|cell| {
            (cell.data_chunks.len(), cell.order.clone(), cell.java_order.len())
        })
    }
}
