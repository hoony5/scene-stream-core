const fs = require("node:fs");
const board = /*BOARD*/;
const directions = new Map([
  ["north", [0, -1]], ["south", [0, 1]], ["east", [1, 0]], ["west", [-1, 0]],
]);
const walls = new Set(board.walls.map(square => square.join(",")));

function play(moves) {
  if (!Array.isArray(moves) || moves.length > 64) throw Error("invalid move array");
  let [x, y] = board.start;
  let energy = board.energy;
  let lit = 0;
  let status = "running";
  for (const move of moves) {
    const delta = directions.get(move);
    if (status !== "running" || !delta) throw Error("invalid move");
    x += delta[0];
    y += delta[1];
    const square = [x, y].join(",");
    if (x < 0 || x >= board.width || y < 0 || y >= board.height || walls.has(square)) {
      throw Error("blocked square");
    }
    energy -= 1;
    if (board.beacons[lit]?.join(",") === square) lit += 1;
    if (board.exit.join(",") === square && lit === board.beacons.length) status = "won";
    else if (energy === 0) status = "lost";
  }
  return {position: [x, y], energy, lit, status};
}

console.log(JSON.stringify(play(JSON.parse(fs.readFileSync(0, "utf8")))));
