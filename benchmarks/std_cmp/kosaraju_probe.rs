// Kosaraju algorithm, a linear-time algorithm to find the strongly connected components (SCCs) of a directed graph, in Rust.
pub struct Graph {
    vertices: usize,
    adj_list: Vec<Vec<usize>>,
    transpose_adj_list: Vec<Vec<usize>>,
}

impl Graph {
    pub fn new(vertices: usize) -> Self {
        Graph {
            vertices,
            adj_list: vec![vec![]; vertices],
            transpose_adj_list: vec![vec![]; vertices],
        }
    }

    pub fn add_edge(&mut self, u: usize, v: usize) {
        self.adj_list[u].push(v);
        self.transpose_adj_list[v].push(u);
    }

    pub fn dfs(&self, node: usize, visited: &mut Vec<bool>, stack: &mut Vec<usize>) {
        visited[node] = true;
        for &neighbor in &self.adj_list[node] {
            if !visited[neighbor] {
                self.dfs(neighbor, visited, stack);
            }
        }
        stack.push(node);
    }

    pub fn dfs_scc(&self, node: usize, visited: &mut Vec<bool>, scc: &mut Vec<usize>) {
        visited[node] = true;
        scc.push(node);
        for &neighbor in &self.transpose_adj_list[node] {
            if !visited[neighbor] {
                self.dfs_scc(neighbor, visited, scc);
            }
        }
    }
}

pub fn kosaraju(graph: &Graph) -> Vec<Vec<usize>> {
    let mut visited = vec![false; graph.vertices];
    let mut stack = Vec::new();

    for i in 0..graph.vertices {
        if !visited[i] {
            graph.dfs(i, &mut visited, &mut stack);
        }
    }

    let mut sccs = Vec::new();
    visited = vec![false; graph.vertices];

    while let Some(node) = stack.pop() {
        if !visited[node] {
            let mut scc = Vec::new();
            graph.dfs_scc(node, &mut visited, &mut scc);
            sccs.push(scc);
        }
    }

    sccs
}

fn build_graph(vertices: usize, seed: u64) -> Graph {
    let mut graph = Graph::new(vertices);
    let mut x = seed | 1;
    for i in 0..vertices {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let edges = ((x >> 33) % 3) as usize;
        for _ in 0..edges {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let target = ((x >> 33) as usize) % vertices;
            graph.add_edge(i, target);
        }
    }
    graph
}

pub fn kosaraju_check(seed: u64) -> u64 {
    let vertices = (seed % 5 + 4) as usize;
    let graph = build_graph(vertices, seed);
    let sccs = kosaraju(&graph);
    let mut total = sccs.len() as u64;
    for (i, scc) in sccs.iter().enumerate() {
        for (j, &v) in scc.iter().enumerate() {
            total = total.wrapping_mul(31).wrapping_add(v as u64).wrapping_add((i * 7 + j) as u64);
        }
    }
    total
}
