#!/usr/bin/env python3
"""Run both pinned official clients in one Oxide world over TCP and UDP."""
import argparse
import json
import struct
import sys
import zlib

from client_smoke import ROOT, prepare_clients, running, wait_ready
from smoke_rules import check_clients


def processor_config(code):
    payload = zlib.compress(struct.pack(">Bi", 1, len(code)) + code + bytes(4))
    return list(struct.pack(">Bi", 14, len(payload)) + payload)


def check_processor_rules(trial, clients, command, save):
    # Restart paused so a new tick cannot mask a missing checkpoint field.
    path = trial / "world-processor.json"
    stored = json.loads(json.loads(path.read_text())["rules_json"])
    if (stored["bannedBlocks"] != ["phase-wall"] or stored["bannedUnits"] != ["oct"]
            or stored["waveSpacing"] != 0 or stored["dropZoneRadius"] != -18):
        raise RuntimeError("world processor rules lost on save")
    neutral = stored["teams"]["0"]
    if neutral["unitCostMultiplier"] != 0.75 or neutral["protectCores"] or neutral["checkPlacement"]:
        raise RuntimeError("wrong derelict team defaults")
    restore = trial / "processor-restart"
    restore.mkdir()
    launch = [path if arg == save else arg for arg in command]
    log = restore / "server.log"
    with running([*launch, "--start-paused"], log, console=True) as server:
        wait_ready(server, log, "Headless Console Ready")
        check_clients(server, clients, restore,
                      "survival:" + json.dumps(stored, separators=(",", ":")), [])
    print("SMOKE_OK processor rules clients=2 bans=2 broadcasts=0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6602)
    parser.add_argument("--simulation-version")
    parser.add_argument("--mode", choices=["survival", "sandbox"], default="sandbox")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("mixed", args.port)
    rejoin = {key: (list(java), log, build) for key, (java, log, build) in clients.items()}
    clients["previous"][0].extend(["mixed-breaker", args.mode])
    clients["target"][0].extend(["mixed-builder", args.mode])
    save = trial / "world.json"
    seeds = ROOT / "tools/smoke"
    world = json.loads((seeds / "smoke-sandbox-build-world-1597.json").read_text())
    if args.mode == "survival":
        # Each vault touches the router and neither touches the item source.
        seed = json.loads((seeds / "smoke-unit-payload-world-1597.json").read_text())
        tile = seed["tiles"][0]
        # The Nucleus spans x=38..42. Both unloaders start with blocked
        # core access. Only the linked one touches the wall at (45,100)
        # that the second client will build after the rule is enabled.
        # Leave the six-copper plan active across several entity snapshots
        # even when the host is also compiling clients on two cores.
        world["rules_json"] = json.dumps(dict(waves=True, waveTimer=True,
                                              buildSpeedMultiplier=0.25, allowCoreUnloaders=False))
        # The joining client can change its factory but must receive the
        # other team's prior command back for the predicted reconstructor.
        for x, block, team in [(104, 378, 1), (110, 380, 2)]:
            pos = (x << 16) | 110
            cells = [pos + (i << 16) + j for i in range(-1, 2) for j in range(-1, 2)]
            world["tiles"].append(dict(tile, position=pos, block=block, team=team, occupied=cells,
                                       inventory=[], power_links=[], enabled=True, health=10.,
                                       config=[0], factory_command=7))
        for x, y, block in [(37, 100, 270), (36, 100, 266),
                            (43, 101, 345), (45, 101, 270), (46, 101, 266)]:
            size = 2 if block == 345 else 1
            cells = [((x + i) << 16) | (y + j) for i in range(size) for j in range(size)]
            world["tiles"].append(dict(
                tile, position=(x << 16) | y, block=block, occupied=cells,
                inventory=[], power_links=[], enabled=block != 266, health=10.0,
                config=[5, 0, 0, 0] if block == 270 else [0],
            ))
        for x, y, block, radius in [(69, 100, 412, 0), (70, 100, 266, 0),
                                     (71, 98, 346, 1), (71, 102, 346, 1)]:
            cells = [((x + i) << 16) | (y + j) for i in range(-radius, radius+1)
                     for j in range(-radius, radius+1)]
            world["tiles"].append(dict(tile, position=(x << 16) | y, block=block, occupied=cells,
                                       inventory=[], power_links=[], enabled=True, health=10.0,
                                       config=[5, 0, 0, 0] if block == 412 else [0]))
        # Sample the receiving vault after the belt has had its turn.
        # Lead mirrors the last copper reading, including across pauses
        # issued by the same processor. Never request this vault explicitly.
        code = b"""getblock building belt 116 98
getblock building store 118 98
sensor seen store @copper
setprop @lead store seen
op mod phase @tick 60
op greaterThan run phase 15
control enabled belt run 0 0 0
end"""
        for x, y, block in [(115, 98, 412), (116, 98, 257), (118, 98, 346), (120, 100, 443)]:
            pos = (x << 16) | y
            radius = int(block == 346)
            cells = [pos + (i << 16) + j for i in range(-radius, radius+1)
                     for j in range(-radius, radius+1)]
            config = [5, 0, 0, 0] if block == 412 else [0]
            if block == 443:
                config = processor_config(code)
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells, config=config,
                                       inventory=[], power_links=[], enabled=True, health=10.0))
        # Both peers join with a dry line. After the builder switches it on,
        # wait long enough for all conduits to sleep. Read the final volume
        # through both a normal vault sync and the tank's private snapshot.
        monitor = b"""getblock building gate 88 115
sensor closed gate @enabled
jump 0 notEqual closed 0
set hidden @oct
setrule ban hidden
setrule ban @retusa
setrule ban "dagger"
set hidden @retusa
setrule unban hidden
set hidden @phase-wall
setrule ban hidden
setrule unitCost 0.75 0
setrule waveSpacing 0
setrule dropZoneRadius -2.25
setblock block @power-node 180 140 1 0
setblock block @battery 185 140 1 0
setblock block @battery 185 140 1 0
wait 1.2
ubind @mace
ucontrol payEnter 0 0 0 0 0
getblock building faucet 121 91
getblock building tank 117 91
getblock building store 118 98
control enabled faucet 1 0 0 0
getblock building furnace 115 88
getblock building bank 116 88
setprop @coal furnace 1
getblock building board 116 93
getblock building half 115 93
printchar 55357
printflush half
read first half 0
print "hp {0} / {1} "
format 7
format 8
printchar first
printchar 56832
printflush board
getblock building source 115 83
getblock building plant 125 83
control enabled source 1 0 0 0
getblock building dock 107 83
setprop @water dock 1500
getblock building barrel 195 100
getblock building receiver 211 100
setprop @copper barrel 75
getblock building assembly 176 110
getblock building upgrade 182 110
setprop @silicon assembly 15
setprop @silicon upgrade 40
setprop @graphite upgrade 40
sensor assemblyUsed assembly @efficiency
sensor upgradeUsed upgrade @efficiency
sensor fractionA assembly @progress
sensor fractionB upgrade @progress
op greaterThan movedA fractionA 0
op greaterThan movedB fractionB 0
op add both assemblyUsed upgradeUsed
op add both both movedA
op add both both movedB
op max production production both
setprop @surge-alloy store production
getblock building gun 145 100
sensor speed gun @timescale
op equal accelerated speed 1.5
op equal normal speed 1
op or validSpeed normal accelerated
op equal invalidSpeed validSpeed 0
op or badSpeed badSpeed invalidSpeed
op mul peakTick accelerated @tick
op max lastPeak lastPeak peakTick
op sub age @tick lastPeak
op lessThan recent age 8
op max peakSpeed speed 1
op mul recentBoost recent 1.5
op max peakSpeed peakSpeed recentBoost
op mul percent peakSpeed 100
op add percent percent badSpeed
setprop @metaglass store percent
sensor repaired gun @health
setprop @sand store repaired
getblock building scanner 166 102
getblock building barrier 164 100
getblock building tower 168 100
setprop @hydrogen tower 10
sensor walluse barrier @efficiency
sensor radaruse scanner @efficiency
op add total walluse radaruse
setprop @pyratite store total
getblock building feeder 69 100
getblock building sorter 70 100
getblock building dry 183 100
sensor produced feeder @efficiency
sensor moved sorter @efficiency
sensor sampled @this @efficiency
sensor slag dry @efficiency
op strictEqual empty slag null
op add total produced moved
op add total total sampled
op add total total empty
setprop @plastanium store total
sensor stock receiver @copper
sensor reload barrel @progress
op mul ready reload 100
setprop @beryllium store stock
setprop @oxide store ready
sensor landed dock @copper
setprop @titanium store landed
sensor heat plant @heat
op add level heat 0.5
setprop @thorium store level
sensor water tank @water
op add rounded water 0.5
setprop @silicon store rounded
sensor joules bank @powerNetStored
op add energy joules 0.5
setprop @graphite store energy
jump repeat always 0 0"""
        repeat = monitor[:monitor.index(b"sensor assemblyUsed")].count(b"\n")
        monitor = monitor.replace(b"jump repeat", f"jump {repeat}".encode())
        # Start both unit lines through the processor. A Dagger waits in
        # the reconstructor. The vault records when both lines advance.
        power = (179 << 16) | 106
        links = []
        for x, block in [(176, 378), (182, 380)]:
            pos = (x << 16) | 110
            cells = [pos + (i << 16) + j for i in range(-1, 2) for j in range(-1, 2)]
            links.append(pos)
            payload = dict(seed["enemies"][0], x=x * 8., y=880.) if block == 380 else None
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells,
                                       config=[0], enabled=True, payload=payload,
                                       inventory=[], power_links=[power], health=100.))
        world["tiles"].append(dict(tile, position=power, block=410, occupied=[power],
                                   config=[0], enabled=True, inventory=[], power_links=links, health=10.))
        # One line dismantles copper walls. The other sends a container
        # that has room for just 18 more items. Record the entire shipment
        # and a typed sensor read made while the input slot is empty.
        cargo_monitor = b"""getblock building store 118 98
getblock building destination 190 73
getblock building salvage 161 70
sensor shipment destination @graphite
setprop @scrap store shipment
sensor work salvage @copper-wall
sensor waiting salvage @payloadCount
sensor fraction salvage @progress
op greaterThan busy fraction 0
op equal empty waiting 0
op mul match work empty
op mul match match busy
op max sampled sampled match
setprop @coal store sampled
end"""
        container = dict(tile, position=0, block=345, occupied=[], inventory=[[3, 282]],
                         power_links=[], config=[0], health=10., enabled=True)
        for x, block, radius in [(154, 416, 2), (158, 398, 1), (161, 404, 1),
                                 (173, 408, 1), (176, 402, 1), (187, 402, 1),
                                 (190, 409, 1), (194, 417, 2), (165, 443, 0)]:
            pos = (x << 16) | 70
            cells = [pos + (i << 16) + j for i in range(-radius, radius + 1)
                     for j in range(-radius, radius + 1)]
            config = {154: [5, 1, 0, 216], 176: list(struct.pack(">Bii", 7, 11, 0)),
                      165: processor_config(cargo_monitor)}.get(x, [0])
            links = []
            if block in (404, 408, 402, 409):
                links.append(pos - 4)
                world["tiles"].append(dict(tile, position=pos-4, block=410, occupied=links,
                                           inventory=[], power_links=[pos], enabled=True, health=10.,
                                           config=[0]))
            payload = dict(tile=container, version=0, sync=[]) if block == 408 else None
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells,
                                       inventory=[[3, 36]] if block == 408 else [],
                                       power_links=links, enabled=True, health=10.,
                                       config=config, payload=payload))
        # Let the unloader deliver to a vault so a tick boundary
        # between two mlog instructions cannot clear an unread batch.
        pos = (190 << 16) | 73
        cells = [pos + (i << 16) + j for i in range(-1, 2) for j in range(-1, 2)]
        world["tiles"].append(dict(tile, position=pos, block=346, occupied=cells,
                                   config=[0], enabled=True, inventory=[], power_links=[], health=10.))
        # An accelerator is not flagged for periodic sync. Check a
        # requested full state as well as the periodic logic vault.
        pos = (231 << 16) | 88
        cells = [pos + (i << 16) + j for i in range(-3, 4) for j in range(-3, 4)]
        world["tiles"].append(dict(tile, position=pos, block=429, occupied=cells,
                                   inventory=[[0, 8000], [1, 8000], [7, 4000], [9, 5000]],
                                   power_links=[pos - 6], enabled=True, health=10., config=[0]))
        world["tiles"].append(dict(tile, position=pos - 6, block=410, occupied=[pos - 6],
                                   inventory=[], power_links=[pos], enabled=True, health=10., config=[0]))
        # The build tower rebuilds one large copper wall away from the players.
        plan = dict(x=217, y=70, rotation=0, block=217, config=[0])
        world["team_build_plans"] = {"teams": [dict(team=1, plans=[plan])]}
        # Only the two same-team panels share a frame. Read its width
        # from an ordinary vault snapshot, not the unsynced panel itself.
        for x, owner in [(220, 1), (221, 1), (222, 2)]:
            pos = (x << 16) | 65
            world["tiles"].append(dict(tile, position=pos, block=439, team=owner, occupied=[pos],
                                       inventory=[], power_links=[], enabled=True, health=10., config=[0]))
        # Track five active consumers. The Manifold constructor and
        # shockwave tower eventually stop consuming, so latch each run.
        meters = b"""getblock building store 118 98
getblock building point 127 70
getblock building turret 129 65
getblock building tower 132 70
getblock building wave 138 70
getblock building hangar 144 70
getblock building launch 231 88
sensor charging launch @efficiency
sensor fraction launch @progress
op strictEqual hidden fraction null
op add report hidden charging
setprop @carbide store report
getblock building panel 221 65
sensor panelWidth panel @displayWidth
setprop @spore-pod store panelWidth
getblock building builder 210 70
sensor goal builder @buildX
op equal selected goal 217
op max planned planned selected
sensor effort builder @efficiency
op max built built effort
getblock block material 217 70
op equal done material @copper-wall-large
op add score planned built
op add score score done
setprop @blast-compound store score
getblock building shipyard 82 64
sensor total shipyard @payloadCount
sensor value shipyard @efficiency
op max fueled fueled value
sensor fraction shipyard @progress
op greaterThan worked fraction 0
op max assembled assembled worked
op add total total fueled
op add total total assembled
setprop @tungsten store total
sensor value point @efficiency
op max a a value
sensor value turret @efficiency
op max b b value
sensor value tower @efficiency
op max c c value
sensor value wave @efficiency
op max d d value
sensor value hangar @efficiency
op max e e value
op add count a b
op add count count c
op add count count d
op add count count e
setprop @phase-fabric store count
end"""
        world.setdefault("enemies", []).append(dict(seed["enemies"][0], id=3000001,
                                                    x=129. * 8., y=71. * 8., health=15.))
        for x, y, block, size, liquid in [(127, 70, 384, 1, None), (129, 65, 385, 2, 0),
                                          (132, 70, 397, 2, 7), (138, 70, 254, 3, 10),
                                          (144, 70, 281, 3, 9), (210, 70, 252, 3, 9)]:
            pos = (x << 16) | y
            start = -((size - 1) // 2)
            cells = [pos + (i << 16) + j for i in range(start, start + size)
                     for j in range(start, start + size)]
            amount = {0: 20., 7: 6., 10: 2., 9: 100.}.get(liquid, 0.)
            if block == 252:
                amount = 10.
            supply = {} if liquid is None else dict(stored_liquid=liquid, liquid_amount=amount,
                                                    liquid_inventory=[[liquid, amount]])
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells,
                                       inventory=[], power_links=[pos-4], enabled=True, health=10.,
                                       production_progress=0.5 if block == 254 else 0.,
                                       config=[0], **supply))
            world["tiles"].append(dict(tile, position=pos-4, block=410, occupied=[pos-4],
                                       inventory=[], power_links=[pos], enabled=True, health=10.,
                                       config=[0]))
        pos = (139 << 16) | 62
        world["tiles"].append(dict(tile, position=pos, block=443, occupied=[pos], inventory=[],
                                   power_links=[], enabled=True, health=10., config=processor_config(meters)))
        # The module contributes the final carbide wall. Wait for a
        # drone to take its slot and start the Disrupt plan.
        panel = dict(tile, position=0, block=243, occupied=[], inventory=[],
                     power_links=[], config=[0], health=10., enabled=True)
        for x, block in [(82, 394), (100, 396)]:
            pos = (x << 16) | 64
            cells = [pos + (i << 16) + j for i in range(-2, 3) for j in range(-2, 3)]
            supply = (dict(payload_inventory=[[50, 6], [243, 19]], stored_liquid=10, liquid_amount=100.,
                           liquid_inventory=[[10, 100.]]) if block == 394
                      else dict(payload=dict(tile=panel, version=0, sync=[])))
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells,
                                       rotation=0 if block == 394 else 2, enabled=True, inventory=[],
                                       config=[0], power_links=[pos-5], health=100., **supply))
            world["tiles"].append(dict(tile, position=pos-5, block=410, occupied=[pos-5], enabled=True,
                                       config=[0], inventory=[], power_links=[pos], health=10.))
        # A non-campaign landing pad can receive a shipment without a
        # sector queue. Keep the batch isolated so reads see all 100 items.
        pos = (107 << 16) | 83
        cells = [pos + (i << 16) + j for i in range(-1, 3) for j in range(-1, 3)]
        world["tiles"].append(dict(tile, position=pos, block=428, occupied=cells,
                                   config=[5, 0, 0, 0], enabled=True,
                                   inventory=[], power_links=[], health=10.0))
        # Record the peak speed in the last eight ticks. Fractional deltas can
        # put a sample between boost expiry and the next pulse. Any reading
        # outside {1, 1.5} latches an error for both observers.
        # A damaged, empty Duo within both pulses. Outside the range of
        # the other lines so the shipment and heat meters run independently.
        node = (144 << 16) | 97
        fast = (141 << 16) | 100
        mend = (144 << 16) | 100
        gun = (145 << 16) | 100
        for pos, block, links in [(fast, 247, [node]), (mend, 245, [node]),
                                  (node, 410, [fast, mend]), (gun, 349, [])]:
            width = 2 if block == 247 else 1
            cells = [pos + (i << 16) + j for i in range(width) for j in range(width)]
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells,
                                       inventory=[], power_links=links, config=[0],
                                       enabled=True, health=70.0 if block == 349 else 10.0))
        # The radar and wall share a supply and a regeneration field.
        # Hydrogen arrives through the processor after both peers join.
        node = (166 << 16) | 97
        barrier = (164 << 16) | 100
        scanner = (166 << 16) | 102
        tower = (168 << 16) | 100
        for pos, block, side in [(barrier, 244, 2), (scanner, 251, 1), (tower, 253, 3), (node, 410, 1)]:
            start = -((side - 1) // 2)
            cells = [pos + ((start+i) << 16) + start+j for i in range(side) for j in range(side)]
            links = [barrier, scanner, tower] if pos == node else [node]
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=cells,
                                       inventory=[], power_links=links, config=[0], enabled=True,
                                       health=30.0 if pos == scanner else 300.0 if pos == barrier else 10.0))
        # No slag is available. @efficiency on this incinerator is null.
        empty = (183 << 16) | 100
        world["tiles"].append(dict(tile, position=empty, block=209, occupied=[empty],
                                   inventory=[], power_links=[], config=[0], enabled=True, health=10.))
        # One heat source, two redirectors, a three-way split and the
        # atmospheric concentrator. The vault reports its received heat.
        for x, y, block, side in [(115, 83, 418, 1), (116, 82, 207, 2), (119, 83, 206, 3),
                                   (122, 83, 208, 3), (125, 83, 201, 3)]:
            lower = -(side // 2) if side % 2 else 0
            cells = [((x + lower + i) << 16) | (y + lower + j) for i in range(side) for j in range(side)]
            world["tiles"].append(dict(tile, position=(x << 16) | y, block=block, occupied=cells,
                                       config=[0], enabled=block != 418, inventory=[], power_links=[],
                                       rotation=0, health=10.0))
        for x in (115, 116):
            pos = (x << 16) | 93
            world["tiles"].append(dict(tile, position=pos, block=430, occupied=[pos],
                                       config=[0], enabled=True, inventory=[], power_links=[], health=10.0))
        # One coal burns for 120 ticks. Compare the settled battery charge
        # with the graph reading delivered by the periodic vault snapshot.
        for x, block in [(115, 308), (116, 306)]:
            pos = (x << 16) | 88
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=[pos],
                                       enabled=True, config=[0], inventory=[], power_links=[],
                                       power_stored=0., health=10.))
        for x, block in [(117, 289), (118, 288), (119, 286), (120, 296), (121, 414)]:
            pos = (x << 16) | 91
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=[pos], rotation=2,
                                       config=[5, 4, 0, 0] if block == 414 else [0],
                                       inventory=[], power_links=[], enabled=117 < x < 121, health=10.0))
        pos = (120 << 16) | 94
        world["tiles"].append(dict(tile, position=pos, block=443, occupied=[pos], enabled=True,
                                   config=processor_config(monitor), inventory=[], power_links=[], health=10.0))
        # Both clients predict this shot. Only the receiving driver can
        # own the two stacks after the first ordinary six-second sync.
        # The second pair starts empty until both clients have joined.
        for x, dx in [(80, 20), (100, 0), (195, 16), (211, 0)]:
            pos = (x << 16) | 100
            power = (x << 16) | 96
            cells = [((x + i) << 16) | (100 + j) for i in range(-1, 2) for j in range(-1, 2)]
            world["tiles"].append(dict(tile, position=pos, block=271, occupied=cells,
                                       inventory=[[0, 35], [1, 18]] if x == 80 else [],
                                       power_links=[power], enabled=True, health=300.0,
                                       config=list(struct.pack(">Bii", 7, dx, 0)) if dx else [0]))
            world["tiles"].append(dict(tile, position=power, block=410, occupied=[power],
                                       inventory=[], power_links=[pos], enabled=True,
                                       health=10.0, config=[0]))
        # One authorized and one foreign switch. The requester predicts
        # both, then the server undoes only the second on that client.
        for x, owner in [(88, 1), (92, 2)]:
            pos = (x << 16) | 115
            world["tiles"].append(dict(tile, position=pos, block=431, team=owner,
                                       occupied=[pos], inventory=[], power_links=[],
                                       enabled=True, health=10.0, config=[10, 1]))
        # Water selected after slag. A disabled void leaves a full source,
        # and a disabled source must preserve its pre-existing module.
        for x in (84, 90, 96):
            pos = (x << 16) | 109
            sink = pos + (1 << 16)
            world["tiles"].append(dict(tile, position=pos, block=414, occupied=[pos],
                                       inventory=[], power_links=[], health=10.0,
                                       enabled=x != 96, stored_liquid=1, liquid_amount=320.0,
                                       liquid_inventory=[[1, 320.0]], config=[5, 4, 0, 0]))
            world["tiles"].append(dict(tile, position=sink, block=415, occupied=[sink],
                                       inventory=[], power_links=[], health=10.0,
                                       enabled=x != 90, config=[0]))
        # Two identical feeds distinguish a powered disposal line from
        # a cold inlet. The slag model holds a non-consuming liquid charge.
        for x in (84, 90, 96):
            pos = (x << 16) | 122
            inlet = pos + (1 << 16)
            power = inlet - 3
            world["tiles"].append(dict(tile, position=pos, block=414, occupied=[pos],
                                       inventory=[], power_links=[], enabled=True, health=10.,
                                       config=[5, 4, 0, int(x == 96)]))
            world["tiles"].append(dict(tile, position=inlet, block=209 if x == 96 else 198,
                                       occupied=[inlet], inventory=[], enabled=True, health=10.,
                                       power_links=[power] if x == 84 else [], config=[0]))
            if x == 84:
                world["tiles"].append(dict(tile, position=power, block=410, occupied=[power],
                                           inventory=[], power_links=[inlet], enabled=True,
                                           health=10., config=[0]))
        # A hot conduit faces a full, incompatible water router. The
        # sender evaporates down to the ten percent pressure threshold.
        for x, block, liquid, amount in [(104, 286, 1, 20.), (105, 289, 0, 120.)]:
            pos = (x << 16) | 122
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=[pos],
                                       inventory=[], power_links=[], enabled=True, health=10.,
                                       config=[0], stored_liquid=liquid, liquid_amount=amount,
                                       liquid_inventory=[[liquid, amount]]))
        # A held container supplies 88 water. A disabled receiver can
        # accept water without pumping it back. Capacities are 100 and 120.
        pos = (112 << 16) | 122
        power = pos - 4
        outlet = pos - (2 << 16)
        container = dict(tile, position=0, block=290, occupied=[], inventory=[],
                         power_links=[], config=[0], health=10., enabled=True,
                         stored_liquid=0, liquid_amount=88., liquid_inventory=[[0, 88.]])
        footprint = [pos + (i << 16) + j for i in range(-1, 2) for j in range(-1, 2)]
        world["tiles"].append(dict(tile, position=pos, block=409, occupied=footprint,
                                   inventory=[], power_links=[power], enabled=True, health=10.,
                                   config=[0], payload=dict(tile=container, version=0, sync=[])))
        world["tiles"].append(dict(tile, position=power, block=410, occupied=[power],
                                   inventory=[], power_links=[pos], enabled=True, health=10.,
                                   config=[0]))
        world["tiles"].append(dict(tile, position=outlet, block=289, occupied=[outlet],
                                   inventory=[], power_links=[], enabled=False, health=10.,
                                   config=[0]))
        # Both transports are empty long before the rotation request.
        for x in (185, 186):
            pos = (x << 16) | 150
            world["tiles"].append(dict(tile, position=pos, block=257, occupied=[pos],
                                       rotation=0, inventory=[], enabled=True, power_links=[],
                                       health=30., config=[0]))
        # The last row of the footprint starts half a tile before its
        # center. The passenger stays in the paused belt after selection.
        pos = 189 << 16 | 155
        cells = [pos + (i << 16) + j for i in range(-1, 2) for j in range(-1, 2)]
        world["tiles"].append(dict(tile, position=pos, block=398, occupied=cells,
                                   enabled=False, inventory=[], power_links=[], config=[0]))
        world["enemies"].append(dict(seed["enemies"][0], id=3_000_100, unit_type=1, health=550.,
                                     x=189 * 8. + 3.25, y=155 * 8. - 11.75, rotation=27.))
        # The one-slot BeamLink starts full. Replace its only connection
        # while both clients predict the change on their loaded grid.
        laser, old, new = [(x << 16) | 123 for x in (174, 198, 222)]
        for pos, links in [(laser, [old]), (old, [laser]), (new, [])]:
            cells = [pos + (i << 16) + j for i in range(-1, 2) for j in range(-1, 2)]
            world["tiles"].append(dict(tile, position=pos, block=319, occupied=cells,
                                       inventory=[], power_links=links, enabled=True, health=100.,
                                       config=[0]))
        # The east ray meets an insulated wall. The other three batteries
        # must remain in north, west, south scan order in the power module.
        for x, y, block in [(124, 122, 317), (130, 122, 306), (124, 128, 306),
                            (118, 122, 306), (124, 116, 306), (127, 122, 220)]:
            pos = (x << 16) | y
            world["tiles"].append(dict(tile, position=pos, block=block, occupied=[pos],
                                       inventory=[], power_links=[], enabled=True, health=10.,
                                       config=[0]))
        world["version"] = 15
    save.write_text(json.dumps(world))
    command = [binary, "--port", str(args.port),
               "--no-tui", "--mode", args.mode, "--save-file", save]
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    previous, previous_log, previous_build = clients["previous"]
    current, current_log, current_build = clients["target"]
    try:
        with running(command, trial / "server.log", console=args.mode == "survival") as server:
            wait_ready(server, trial / "server.log", "Headless Console Ready")
            with running(previous, previous_log) as first:
                wait_ready(first, previous_log, f"MIXED_READY {previous_build}")
                if args.mode == "survival":
                    server.stdin.write(b"rules add allowCoreUnloaders true\n")
                    server.stdin.flush()
                    wait_ready(server, trial / "server.log", "Updated global rule 'allowCoreUnloaders'")
                with running(current, current_log) as second:
                    if second.wait(timeout=55) or first.wait(timeout=20):
                        raise RuntimeError("client failed")
            if server.poll() is not None:
                raise RuntimeError("server stopped during mixed session")
            for _, log, build in clients.values():
                text = log.read_text()
                if (f"SMOKE_OK discovery client={build} " not in text
                        or f"SMOKE_OK load-world client={build} " not in text
                        or f"SMOKE_OK diagnostic client={build} flags=14 ack=" not in text
                        or f"SMOKE_OK preview client={build} records=80 batches=75/5" not in text
                        or f"SMOKE_OK mixed client={build} " not in text
                        or f"place=true idle=true break=true mode={args.mode} firingBuilder=true chat=true predictedShot=true duplicateCalls=0" not in text):
                    raise RuntimeError(f"missing success marker for {build}")
                if args.mode == "survival" and f"SMOKE_OK accelerator client={build} capacity=21000 " not in text:
                    raise RuntimeError(f"missing accelerator state for {build}")
                if args.mode == "survival" and f"SMOKE_OK beam link client={build} ends=3 " not in text:
                    raise RuntimeError(f"missing BeamLink replacement for {build}")
                if args.mode == "survival" and f"SMOKE_OK setblock client={build} edits=2 links=0 " not in text:
                    raise RuntimeError(f"missing world processor tile edits for {build}")
                if args.mode == "survival" and f"SMOKE_OK turn client={build} rotation=1 peer=0 " not in text:
                    raise RuntimeError(f"missing idle belt rotation for {build}")
                if args.mode == "survival" and f"SMOKE_OK screens client={build} width=52 " not in text:
                    raise RuntimeError(f"missing team screen width for {build}")
                if args.mode == "survival" and f"SMOKE_OK rebuild client={build} checks=3 " not in text:
                    raise RuntimeError(f"missing tower reconstruction for {build}")
                if args.mode == "survival" and f"SMOKE_OK shipyard client={build} checks=28 " not in text:
                    raise RuntimeError(f"missing shipyard readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK station client={build} powered=5 " not in text:
                    raise RuntimeError(f"missing station readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK cargo client={build} salvage=1 shipped=300 " not in text:
                    raise RuntimeError(f"missing cargo line readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK production client={build} readings=4 " not in text:
                    raise RuntimeError(f"missing production readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK barrel client={build} stock=75 progress=100 " not in text:
                    raise RuntimeError(f"missing second driver shipment for {build}")
                if args.mode == "survival" and f"SMOKE_OK active client={build} checks=4 " not in text:
                    raise RuntimeError(f"missing active efficiency readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK support client={build} efficiency=2 " not in text:
                    raise RuntimeError(f"missing regeneration or efficiency readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK projector client={build} speed=150 " not in text:
                    raise RuntimeError(f"missing overdrive and repair readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK landing client={build} calls=1 copper=100 " not in text:
                    raise RuntimeError(f"missing landing pad shipment for {build}")
                if args.mode == "survival" and f"SMOKE_OK heat client={build} source=1000 plant=333 " not in text:
                    raise RuntimeError(f"missing temperature readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK formatted client={build} units=11 high=55357 " not in text:
                    raise RuntimeError(f"missing formatted processor message for {build}")
                if args.mode == "survival" and f"SMOKE_OK generator client={build} coal=1 " not in text:
                    raise RuntimeError(f"missing paired battery readings for {build}")
                if args.mode == "survival" and f"SMOKE_OK conduit client={build} mirrored=120 " not in text:
                    raise RuntimeError(f"missing conduit wake trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK logic belt client={build} " not in text:
                    raise RuntimeError(f"missing processor vault trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK payEnter client={build} mace=1 " not in text:
                    raise RuntimeError(f"missing live payEnter trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK router client={build} " not in text:
                    raise RuntimeError(f"missing live router trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK mass driver client={build} cargo=35/18" not in text:
                    raise RuntimeError(f"missing live mass driver trace for {build}")
                role = "undo" if build == current_build else "forward"
                if args.mode == "survival" and f"SMOKE_OK switches client={build} received={role} " not in text:
                    raise RuntimeError(f"missing switch prediction trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK commands client={build} received={role} orders=4/7 " not in text:
                    raise RuntimeError(f"missing factory and reconstructor orders for {build}")
                if args.mode == "survival" and f"SMOKE_OK source client={build} " not in text:
                    raise RuntimeError(f"missing live source trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK disposal client={build} " not in text:
                    raise RuntimeError(f"missing incinerator trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK flow client={build} rays=3 " not in text:
                    raise RuntimeError(f"missing pressure and power trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK unloader client={build} water=40/48 " not in text:
                    raise RuntimeError(f"missing container transfer trace for {build}")
                if args.mode == "survival" and f"SMOKE_OK access client={build} direct=0 linked=1 " not in text:
                    raise RuntimeError(f"missing core access trace for {build}")
                print(text.strip())
            if args.mode == "survival":
                server.stdin.write(b"save processor\n")
                server.stdin.flush()
                wait_ready(server, trial / "server.log", "Saved runtime world to")
        if args.mode == "survival":
            check_processor_rules(trial, rejoin, command, save)
    except Exception:
        for path in trial.rglob("*.log"):
            print(path, path.read_text()[-5000:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
