//! Bounded grid game contract and independent Rust rules evaluator.
use super::{Language, identifier};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum GameDomain {
    GridGame,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Board {
    width: i16,
    height: i16,
    start: [i16; 2],
    exit: [i16; 2],
    walls: Vec<[i16; 2]>,
    beacons: Vec<[i16; 2]>,
    energy: u8,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Direction {
    North,
    South,
    East,
    West,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Running,
    Won,
    Lost,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    position: [i16; 2],
    energy: u8,
    lit: usize,
    status: Status,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Example {
    input: Vec<Direction>,
    expected: Snapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GameBlueprint {
    domain: GameDomain,
    pub name: String,
    pub language: Language,
    pub board: Board,
    examples: Vec<Example>,
}

impl Board {
    fn contains(&self, [x, y]: [i16; 2]) -> bool {
        (0..self.width).contains(&x) && (0..self.height).contains(&y)
    }

    fn play(&self, moves: &[Direction]) -> Result<Snapshot, String> {
        if moves.len() > 64 {
            return Err("grid_game_move_bound".into());
        }
        let mut state = Snapshot {
            position: self.start,
            energy: self.energy,
            lit: 0,
            status: Status::Running,
        };
        for direction in moves {
            if state.status != Status::Running {
                return Err("grid_game_terminal_move".into());
            }
            let [dx, dy] = match direction {
                Direction::North => [0, -1],
                Direction::South => [0, 1],
                Direction::East => [1, 0],
                Direction::West => [-1, 0],
            };
            let [x, y] = state.position;
            let square = [x + dx, y + dy];
            if !self.contains(square) || self.walls.contains(&square) {
                return Err("grid_game_blocked_move".into());
            }
            state.position = square;
            state.energy -= 1;
            if self.beacons.get(state.lit) == Some(&square) {
                state.lit += 1;
            }
            if square == self.exit && state.lit == self.beacons.len() {
                state.status = Status::Won;
            } else if state.energy == 0 {
                state.status = Status::Lost;
            }
        }
        Ok(state)
    }
}

impl GameBlueprint {
    pub fn validate(&self) -> Result<(), String> {
        let board = &self.board;
        if !matches!(self.language, Language::Python | Language::Javascript)
            || !identifier(&self.name)
            || !(2..=8).contains(&board.width)
            || !(2..=8).contains(&board.height)
            || !(1..=64).contains(&board.energy)
            || !(1..=8).contains(&board.beacons.len())
            || board.walls.len() > 61
            || !(3..=16).contains(&self.examples.len())
            || !self.examples.iter().any(|example| example.input.is_empty())
        {
            return Err("invalid_grid_game_shape".into());
        }
        let mut occupied = BTreeSet::new();
        for square in [board.start, board.exit]
            .into_iter()
            .chain(board.beacons.iter().copied())
            .chain(board.walls.iter().copied())
        {
            if !board.contains(square) || !occupied.insert(square) {
                return Err("invalid_grid_game_square".into());
            }
        }
        let mut won = false;
        let mut lost = false;
        for example in &self.examples {
            let observed = board.play(&example.input)?;
            if observed != example.expected {
                return Err("grid_game_example_mismatch".into());
            }
            won |= observed.status == Status::Won;
            lost |= observed.status == Status::Lost;
        }
        if !won || !lost {
            return Err("grid_game_terminal_coverage_incomplete".into());
        }
        Ok(())
    }

    pub fn interface(&self) -> Value {
        json!({"schema":"development.interface/v1","domain":"grid_game","name":self.name,"board":self.board,
            "input":{"type":"direction_array","max_items":64,"directions":["north","south","east","west"]},
            "output":{"type":"grid_game_snapshot","status":["running","won","lost"]}})
    }

    pub fn system(&self, contract_sha: &str) -> Value {
        json!({"schema":"development.system/v1","interface_sha256":contract_sha,
            "language":self.language,"entry":"stdin_json_stdout_json",
            "components":[{"id":"input","owns":"validation"},
                {"id":"compute","owns":"bounded_grid_game","depends_on":["input"]},
                {"id":"output","owns":"serialization","depends_on":["compute"]}],
            "external_packages":[],"network":false,"deployment":false})
    }

    pub fn source(&self) -> String {
        let board = json!(self.board).to_string();
        match self.language {
            Language::Python => include_str!("grid_game.py").replace("/*BOARD*/", &board),
            Language::Javascript => include_str!("grid_game.cjs").replace("/*BOARD*/", &board),
            Language::Csharp | Language::Postgresql => {
                unreachable!("game language rejected during validation")
            }
        }
    }

    pub fn cases(&self) -> Vec<(Value, Value)> {
        self.examples
            .iter()
            .map(|example| (json!(example.input), json!(example.expected)))
            .collect()
    }

    pub fn invalid_cases(&self) -> Vec<Value> {
        let mut invalid = vec![
            json!({}),
            json!([true]),
            json!(["jump"]),
            json!(vec!["north"; 65]),
        ];
        for example in &self.examples {
            if example.expected.status != Status::Running && example.input.len() < 64 {
                let mut trailing = example.input.clone();
                trailing.push(Direction::North);
                invalid.push(json!(trailing));
                break;
            }
        }
        invalid
    }
}
