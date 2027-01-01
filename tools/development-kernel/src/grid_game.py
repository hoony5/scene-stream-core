import json
import sys

BOARD = json.loads(r'/*BOARD*/')
DIRECTIONS = {"north": (0, -1), "south": (0, 1), "east": (1, 0), "west": (-1, 0)}
WALLS = {tuple(square) for square in BOARD["walls"]}


def play(moves):
    if type(moves) is not list or len(moves) > 64:
        raise ValueError("invalid move array")
    x, y = BOARD["start"]
    energy = BOARD["energy"]
    lit = 0
    status = "running"
    for move in moves:
        if status != "running" or type(move) is not str or move not in DIRECTIONS:
            raise ValueError("invalid move")
        dx, dy = DIRECTIONS[move]
        x += dx
        y += dy
        if not (0 <= x < BOARD["width"] and 0 <= y < BOARD["height"]) or (x, y) in WALLS:
            raise ValueError("blocked square")
        energy -= 1
        if lit < len(BOARD["beacons"]) and BOARD["beacons"][lit] == [x, y]:
            lit += 1
        if [x, y] == BOARD["exit"] and lit == len(BOARD["beacons"]):
            status = "won"
        elif not energy:
            status = "lost"
    return {"position": [x, y], "energy": energy, "lit": lit, "status": status}


if __name__ == "__main__":
    print(json.dumps(play(json.load(sys.stdin)), separators=(",", ":")))
