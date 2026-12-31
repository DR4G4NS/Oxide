# Architecture

Oxide targets **160.9** and retains **160.5** compatibility. Both releases advertise build 160 in the connection packet. They share a wire format and can join the same world. A server runs one set of gameplay rules for everyone. The default is 160.9. Use `--simulation-version 160.5` to select the previous behavior for the whole server.

[compat/current.toml](compat/current.toml) pins the reference releases. For packet order and data widths, use the manifests and the matching JAR. See [navigation.md](navigation.md) for tracing a behavior and [CONTRIBUTING.md](CONTRIBUTING.md#validation) for local checks.

## Authoritative flow

```text
client packet
  → listener/session: bounded decode, authenticate, validate action
  → buildings/config: TypeIO → typed value
  → buildings/placement: shared created/placed lifecycle
  → domain (power, sandbox, reactor, economy, erekir, combat, units)
  → DynamicWorld: single authoritative state
  → writeSync / RPC codec: adapt state to the official client
```

The Mindustry client predicts buildings between snapshots. Every resource, link, progress field, and `Building.writeSync` animation field must exist and advance in `DynamicWorld`. Raising snapshot frequency does **not** fix missing simulation.

## Modules

| Surface | Responsibility |
|---|---|
| `network/listener` | Framing, session, actor authority, tick, emit. Not per-block rules. |
| `network/wire` | Encode/decode. Must not import listener. |
| `network/buildings/config` | TypeIO boundary. `DynamicTile.config` is a **complete object** (tag + payload). |
| `network/buildings/placement` | `after_placement` once: player, unit, `ucontrol build`. |
| `network/buildings/power` | PowerNode/PowerSource specs, `power_links`; range ≠ live graph. |
| `network/buildings/sandbox` | Item/liquid sources and voids on the server. |
| `network/buildings/reactor` | Pure transition; tick emits `ReactorOverheat`. |
| `network/economy` | Serpulo orchestration + `economy/erekir`. |
| `network/simulation` | World-loop phases (logic/waves/units/payloads/power). |
| `network/session` | Connections, replay, unknown packets. |
| `tui/` | Operator UI; **out of** vanilla parity. |

Domains must not import listener, runtime, console, or TUI (**ARCH001–ARCH002**). Emit through `&dyn FrameEmit`, not connection maps or outbound helpers (**ARCH003–ARCH006**).

Valid handler: decode with limits → authenticate → delegate **without** holding a `DashMap::Ref` → persist/broadcast after a valid mutation.

### Combat timing

[Unit aim](src/network/combat/aim.rs) drives the [weapon mounts](src/network/combat/mounts.rs) from the initialized catalog. Each mount advances its own reload, rotation and pending shots. The fixed volleys in `combat/projectiles/legacy.rs` and the older shared weapon clock in `combat/unit_combat/legacy.rs` compile only for regression tests that inject shots. Use [CheckVolleys](tools/inspect/CheckVolleys.java) and [CheckMounts](tools/inspect/CheckMounts.java) to compare the live path.

A saved CommandAI takes precedence over the team's default provider.
Controller reset consults the current rules again. A wave team's rebuild
or assist order keeps CommandAI as its owner while BuilderAI delegates
movement to FlyingAI or GroundAI. On a worker with a saved mining tile,
the status pass charges the first tick. MinerAI takes over the remaining
beam after that pass and can clear it immediately at a full core.

CommandAI and LogicAI steer before changing elevation. Their weapons use the new height for firing permission. An explicit attack or the target acquired during patrol can bring a boosted unit down within range. The [landing check](src/network/units/terrain.rs) shares an index across these turns. MinerAI and BuilderAI also adjust height before firing. An early return, for example when a core is full or the leader stops building, preserves the current height. For a possessed unit, the network input checks the trigger at the height observed on receipt. The pilot then updates lift before weather and unit updates, including in the editor. Its weapons see the new height. Simultaneous landing requests use [player group order](src/network/simulation/teams/assignment.rs). Each pilot sees the heights set by earlier pilots.

Flare, Horizon and Quad use the last displacement divided by the tick length to decide if the aircraft is moving fast enough to fire. Remote players supply velocity directly. A projectile can inherit the aircraft's velocity even when a collision changes its displacement. Horizon and Quad share one secondary target across their mounts. The controller retains the target while the two hit circles overlap. JSON checkpoints preserve this lock and the generation of the building.

Delayed unit rounds, turret salvos and laser arcs share `GameState.extras.rounds`. The simulation drains due shots in submission order before the next movement pass. A turret callback retains the position and generation of the building. Its current team, angle and aim determine the outgoing shot.

[Remote control](src/network/units/interpolation.rs) keeps the player’s
position after physics contacts separate from the controlled body’s
interpolated position. The input handler applies the strict displacement
limit before recording a target. After sampling the player, the server
checks the build plan and mining range at the current position. The unit
then interpolates on its last packet interval before weapon targeting. Possession and
respawn reset that interval. A same-body `/sync` preserves it. A disconnect
discards it, so JSON and MSAV never contain a socket clock.

[Processor control](src/logic/control/shoot.rs) converts `shoot` from tiles to
world units. For `shootp` it samples the object once using the same ammo
selection and interception as the gun. `@shootX` and `@shootY` observe
that point immediately in tiles. The turret processes the firing request
on its own turn. Player possession takes priority while the processor
timer continues to run. Old checkpoints can still refer to a unit by ID.
The optional `hold_fraction` retains the normalized warmup clock across
JSON saves. When absent the gun derives it from the old tick count.

The physics pass records unit positions and displacements. Turrets use that displacement to predict interception. Projectile contact queries traverse the team trees in the order set by the positions at the start of the tick. The narrow phase uses both moving hitboxes. A beam performs its own line query. See [sweep.rs](src/network/combat/sweep.rs) and [projectiles.rs](src/network/combat/projectiles.rs).

Equal-cost shots use the traversal order of the team's spatial index.
The [building tree](src/network/units/nearby/sites.rs) changes during
placement, retirement and capture. Its optional revision 15 JSON record
`terrain.site_order` stores positions in visit order and the subdivision
of groups of exactly five. The optional `synced` list for each team
records the registration order of centers that send periodic updates.
A capture moves a center to the end of its new team's list. Restore
checks membership before replacing either order and derives bounds from
the loaded buildings. Older JSON saves keep the rebuilt flag order.
Native saves rebuild both indexes by scanning rows from bottom to top,
then columns from left to right.
Turrets, units and repair or speed projectors collect nearby origins
before reading or mutating tiles. Their precise range checks include
the target size. Eligibility, health and fog come from the live world.
Core capacity queries include all team layers near each core because
ownership changes before registration during a capture. A container
touching multiple cores contributes once. During initial loading, before
the tree is published, these queries can still scan the registries.

Falling aircraft leave ordinary weapon searches on death but retain a slot in the unit group until impact. [The unit pass](src/network/combat/destruction/wrecks.rs) visits wrecks alongside command and logic controllers. When a body lands, the last member takes its slot and acts immediately. [CheckWreckCombat](tools/inspect/CheckWreckCombat.java) checks the resulting damage, shields, projectile order and random state through overlapping descents.

[The unit group](src/state/physics/unit_group.rs) holds an ordered set
of IDs. The [scheduler](src/network/simulation/waves.rs) follows the
live slot order for command, logic, player and wave controllers, transports
and guided missiles, including changes during the tick. Pickup can
remove an earlier entry, giving the carrier a second turn and moving the
last unit behind the cursor. A passenger released into a new slot can
act before this tick ends. Each callback runs outside the group lock.

[Group orders](src/network/units/formation.rs) share a destination.
[The JSON checkpoint](src/network/combat/checkpoint/formation.rs)
keeps each member's original offset, the offset after checking obstacles
and whether the group was airborne. Only units with an active order
can resume a slot. Incomplete input batches belong to the connection.
Native controller records carry the target and queue without these slots.

[Navigation checkpoints](src/network/units/unit_orders/flow/checkpoint.rs)
record the current waypoint and elapsed updates since each request or
field was used. Ages survive a new process starting at tick zero.
The worker rebuilds costs from the loaded terrain over the same regions,
leaving requested extensions for the following pass. A terrain change
invalidates the cached grids before capture. Requests still distinguish
a stale ray from a waypoint valid until the unit crosses a tile boundary.

[Missile guidance](src/network/combat/guidance.rs) follows the original
launcher. On removal, each outstanding missile keeps the last aim point
and whether its source was alive. A dead source can still identify a belt.
A live passenger retains control after its release under a new unit ID.
JSON checkpoints and secondary missiles carry this state.
[Timed missiles](src/network/units/timed.rs) steer using the age at
the start of the turn. They advance their elapsed time after movement,
using the same single-precision sum for expiration, native saves and
unit sync. A native reload retains the instance's lifetime and age.
JSON retains both fields alongside the remaining ticks used by older
readers. Checkpoints with just a countdown derive the elapsed age once.

The missile controller checks for targets on a four-tick interval using
the world's visible clock. A destroyed target resets the start of the
interval to one tick in the future. A shorter step can therefore trigger
the next search immediately. Changing teams or unloading the last
payload from an Erekir builder can invalidate the lock while leaving
the timer alone. JSON stores the interval origin. A native load starts
a new controller with a search due.

[Falling bodies](src/network/combat/destruction/wrecks/checkpoint.rs)
retain their inventory and payloads. An ordered snapshot combines them
with the active group before native serialization and entity sync.
[Circle contacts](src/network/units/physics.rs) retain each aircraft's
place in the layer through death. A pending displacement from its last
live frame applies to the falling body before the next sample. Each spawn
queues its ID and collision layer as it joins the unit group. Physics
adds all queued bodies before retiring stale ones. Removing a ground
unit can move an aircraft in the unit group while keeping the aircraft
in its original air slot. A live passenger keeps its slot and pending
displacement when it receives a new ID.
[JSON checkpoints](src/network/units/physics/checkpoint.rs) keep the
pending displacements, per-layer order, random streams and motion samples
of saved bodies. Capture retires stale IDs on a copy. Load checks that
every participating body occurs once in the correct layer.
A native load starts a new contact frame, reconstructs drag and clears
the transient death flag.
During the remaining descent, enemy searches can select the aircraft
and command orders can follow it until the next kill or impact.
[Processor radar](src/logic/radar.rs) uses the team lists in group
order and still considers a targetable aircraft after a kill. Its
[sensors](src/logic/sensing.rs) read the current motion, shield and
inventory until removal. The transient death flag determines `@dead`
and controller validity even when health remains negative. A former
core avatar without an owner retires on its first update. A restored
CommandAI can receive orders and run its weapons after the descent step. It uses the same
steering code without integrating velocity twice. The aircraft keeps
its group slot and mount timers until it lands. The
optional JSON `falls` entries preserve transient drag, this movement
state and pending orphan removal. A processor may bind a visible aircraft
but can only take over a valid controller. [LogicAI](src/network/units/control.rs)
advances its own lease inside the descent turn. It shares steering,
aim and weapon updates with live units after the fall step integrates
velocity. Physics samples the displacement of the falling hull and sync
carries its actual elevation, including fractional altitudes on a live
aircraft. Releasing control starts new search intervals. A reference to
a killed aircraft can still release its old controller without enabling
new orders. Its weapons keep the previous trigger, rotation request and
burst timers until impact. A dead aircraft releases its pilot
but retains its aim and weapon commands. Both core ships and piloted
units on the map keep their own aim during projectile cleanup. Manual repair beams keep tracing
the last aim even if the pilot disconnects or receives a new ship.
The mining timer, delayed item transfers and current stack follow the
aircraft. A core ship takes its queue, pause state and work time from the
outgoing session. The last reliable snapshot carries its original stack
while the next pilot inventory starts empty. Reapplying a supported
command clears the mining tile and construction plans. A core pilot's
pending deliveries switch to the detached hull ID before the session
can be reused. Impact retires the mounts and cancels any
remaining callbacks for that hull. A lethal hit also retires a processor's
lease. The miner keeps its tile on the hull and the builder retains its
queue and accrued time, including fractional ticks. This lets both finish
work during descent without accepting new instructions.
Work instructions need an editable body.
The read-only pose used to query an aircraft during movement cannot
authorize a transfer. [Processor orders](src/logic/view.rs) resolve
the worker before accessing storage and release each guard before
accessing the next entity. The transfer clock retires with the ID.

Status durations keep running in flight. The status pass records a lethal
hit as it happens, so healing later in the same list can raise health
while the aircraft remains dead. A JSON fall with positive health requires
the optional `healed` marker and an inactive controller. On a native load
the death flag is clear. A restored hull that recovers above zero before
another kill finishes its turn in the same slot and resumes live updates
on the next frame.

A world processor with a unit reference can still use `setprop` and
`status` during the descent. The body leaves the impact queue for the
write and returns at the same position. A positive health write can
restore a controller loaded from MSAV. Once the processor has caused
a death, even a second instruction in the same program sees the dead
body. The new status durations are visible before the next unit turn
applies their modifiers.

The core ship uses the same status pass. On a lethal hit its falling body
keeps the resulting health, including overkill or a later heal. The profile
waits for respawn with zero health. Only an in-progress group turn advances
the newly killed ship immediately, with the status pass already consumed.

A restored aircraft can enter a payload building during its descent.
[Selection](src/network/economy/factories/pilot.rs) removes the aircraft
from the falling group and checks the receiver generation again. If that
check fails, the aircraft returns to its original slot. During transit only
the passenger owns the body. Discharge registers a single falling aircraft
under the passenger ID. JSON preserves its drag, and an MSAV read restores
the unit type's initial drag. The exception for negative passenger health
requires a saved descent, a compatible aircraft and a processor controller.

[Command targeting](src/network/combat/aim/command/preference.rs)
uses the order present at the start of the weapon update. The next scan
is due after ten ticks with an explicit attack and twenty otherwise.
An unloaded carrier or a new ally can block a fallback search during
that update. Only losing the body itself resets the timer. An optional
`ordered` entry in the JSON tracking state preserves the previous target's
identity, position, radius and elevation for this decision after removal.
The movement pass can then clear the order and advance the queue.
Session targets are detached before saving.

The optional `work_command` field on
the weapon state identifies an active repair, rebuild or assist controller
so JSON can resume its clock. Changing commands clears the active plan.
The unit retains up to ten ticks of accumulated construction work, even
during a move. The two initial search intervals belong to the new
controller. [Mining](src/network/units/mining.rs)
and construction run before impact. Both a player and an autonomous
builder finishing a site update the objective and campaign counters.
The [placement effect](src/network/buildings/construction.rs) uses a
per-world monotonic clock for the pitch draw shared with combat. The
last sound timestamp is transient. The payload step runs at the
carrier's current pose, even during a fall. Building cargo is evaluated
at impact.

Portable buildings see their carrier's grid before their consumption
update. [Drills](src/network/economy/drilling.rs), pumps and separators
share their work and input clocks with the placed controllers. Empty
proximity prevents automatic transfers to the old site. Detached
extractors have no floor yield. The [Regen Projector](src/network/economy/regen.rs) remembers the
position of its last target scan until a world edit. A projector in the
unit group can commit pending repairs before the first placed projector
runs. Subsequent submissions stay pending until the next simulation step.

The optional [combat record](src/network/combat/checkpoint.rs) in revision
15 binds the controller and mount clocks to each saved unit ID and type.
It restores them after the live and falling groups split. It also records
the combat random stream and the order of outstanding bursts. Reading a
checkpoint validates the number of mounts and each pending shot against
the initialized pattern. Turret bursts, unit shots and laser arcs share
a queue. A delayed barrel refers to the original building generation and
an initialized ammo entry. Restoring the queue rebuilds each pending count.
A picked-up gun shares the empty tile with the rest of the cargo. Its
[delayed rounds](src/network/combat/turrets/airborne.rs) retain the same
position in the queue. The instance generation identifies the gun in a
moving or falling hold, then follows it to the new tile on placement.
The JSON reader requires exactly one matching carried gun per pending
burst. A carried Scathe [updates the aim](src/network/combat/guidance.rs)
of its own missiles by generation, including split rounds. On placement
the missiles follow its new tile. Updating one carried turret cannot
overwrite the aim of another at the shared empty tile. Player locks expire
with the owning session.

[Attack orders](src/network/units/orders.rs) keep the target reference
and the current destination separate. A new reference occupies the active
slot immediately. Until the controller computes its destination, processors
and the network can still see the previous point or no point at all. A
demolished building retains its tile in the active slot or queue until
the unit's next turn. JSON preserves its retired state. A native save
carries the tile alone, so a native load resolves the occupant again.

[Logic controllers](src/network/combat/checkpoint/logic.rs) retain the active
mine tile, boost, firing target, last build plan and fractional progress for
the remainder of the saved lease. Each active body checks its lease in its
unit group slot. At expiry the old controller can still set mount commands
before yielding movement. The replacement takes its first turn on the next
tick. An unbound miner keeps its current tile on the body. It advances the
beam at the position reached by velocity, before steering or flight wobble.
A stop or first takeover clears that selection without resetting the clock.
Each independent mount can keep a coordinate, projectile slot or
unit, player or building lock after release. These optional references
survive JSON reloads until a new scan or loss of the target. A building
lock includes the placement generation. A replacement at the same tile
requires a fresh lock. `ucontrol targetp` distinguishes projectile IDs
from unit IDs. It samples the motion of the shooter and target each
turn, dividing their relative displacement by the current tick length for
weapons that inherit velocity. A removed unit leaves its last position
and displacement. Item transfer cooldowns belong to the unit and survive
`ucontrol unbind`. Query caches use program instance IDs and start empty.
Native MSAV loads still initialize the controller from the unit record.

[Transport commands](src/network/combat/checkpoint/transport.rs) remember
which receiver was selected on the last tick and which operation is active
at a looping stop. The checkpoint excludes replaced receivers and checks
unit type, order and building generation before installing these records.
Older saves use the controller's initial selection.

[Mining](src/network/combat/checkpoint/mining.rs) preserves the selected ore,
beam, return trip and two search timers. Items in flight retain their
delivery order and remaining time when a hull changes orders. A delivery
bound to a departing player's core avatar expires with that session.

The [projectile group](src/network/combat/checkpoint/flights.rs)
keeps ordered slots, including references to the existing `driver_bolts`
array, and a separate queue of rounds that have yet to fire. A release
computes its RPC from the projectile and muzzle. Saved bytes can never
supply an outbound frame. Native saves still use the Mindustry unit record
and omit the transient bullets.

[Projectile references](src/state/destruction/references.rs) give processors
a stable object key separate from the flight ID. The key moves with the
interval timer slot. It holds the final sample until the next pooling
pass and then follows whichever shot takes that slot. An ordinary weapon
can take a slot previously exposed by the `bullet` instruction. Only
exposed objects need this extra record. JSON keeps these records with
the timers and validates unique slots, live flight IDs and sample bounds
before installation. The reverse lookup is rebuilt on read.

The pool accepts 5,000 free objects. A release outside that limit keeps
a distinct identity with no reusable slot. Its final observation resets
once on the next pooling pass. [Reference cleanup](src/network/combat/contacts/references.rs)
keeps objects held by processor variables, weapon mounts and controllers,
including carried units. It runs on overflow and after another 60 physics
passes while discarded references remain. Normal play within the limit
requires no scan.

The [destruction queue](src/network/combat/checkpoint/effects.rs)
saves the delay and insertion order for damage, liquid spills, reactor
ignitions and team cleanup. The core removal callback waits until the
next frame so an intervening replacement can still save the team.
Checkpoints discard expired player sessions and references to replaced
buildings. An elimination task checks the unit’s team when it runs.
Two short lists of final positions preserve one last escort update.

[Core destruction](src/network/combat/cores.rs) remembers the last team
that hit an enemy core, even before a rule change enables capture.
When `coreCapture` is enabled, replace the lost instance before testing
victory. The provisional core blocks team damage until the next clock
update recreates it and sends `SetTile`. The queued call follows the
tile. JSON preserves the attacker and this pending work. MSAV stores
the building present at the instant of the save.

[Unit limits](src/network/combat/limits.rs) apply once in native insertion
order. Wave spawns, reinforcements, death abilities and console spawns
check the available slots at insertion. The factory and logic paths
also check bans before creation. Rejection frees a slot immediately.
The body remains readable until the next application turn,
even when play is paused. The first checkpoint can precede that turn.
Revision 15 stores the pending IDs separately so a restart never reruns
the cap check on a formation admitted under earlier rules. Team counts
include active core avatars and carried units through the carrier's impact.

## Time and persistence

The scheduler delegates each active step to [simulation/frame.rs](src/network/simulation/frame.rs).
The editor keeps the wave clock, fog and player updates running. Only
player-controlled units and core avatars receive a unit turn. Autonomous
units remain visible to queries. Power graphs, buildings, projectiles and
weather resume when editing ends. A building placed in the editor can
receive items, but remains outside the building update group. JSON keeps
this per-instance flag. MSAV loads rebuild membership under the file's
rules, before applying host overrides. Network delivery and periodic
saves stay in the scheduler. If a step takes a full tick period or longer,
the scheduler releases the world lock and sets the next deadline 1 ms
ahead so Tokio can poll sockets. Steps that finish in time keep their
original deadlines. The simulation still measures the whole elapsed interval.

[Power components](src/network/economy/power/graph.rs) can be reused
between the grid pass and diode turns. The meter holds a single in-memory
copy of the ordered vertex identities, teams, block types, ranges,
footprints and links. A beam can connect buildings without changing the
terrain revision, so the graph checks every one of these fields before
reusing membership. Demand, production and battery levels are sampled
separately. A diode validates the current set of vertices against the
meter and copies only batteries on a match. Each transfer still reads
current charge in grid order. Neither save format stores the topology cache.

[Native loads](src/network/economy/power/native.rs) visit buildings by
the first occupied cell. Smaller networks append to larger ones, with the
neighbour first on a tie. An extractor can join on a neighbouring
building's proximity update. The resulting ranks order the floating-point
sums of demand, production and batteries. The optional JSON field
`terrain.power_order` retains the surviving members by origin after
loading and [rewiring](src/network/economy/power/rewire.rs). Each rank
belongs to one generation. On a cable addition an equal partner joins
the configuring node's graph. On removal, a breadth-first traversal
starts at that node, then at the other endpoint if still unvisited.
Each new graph updates its batteries immediately, including when a
second path still joins both ends. Replacing an array of links runs
the removals and additions in order.
Earlier checkpoints without the field keep their previous placement order.

A connected builder spends its [plan queue](src/network/buildings/construction/queue.rs)
in the turn of the controlled unit. The physical unit order decides which
site can charge a scarce material. A pilot's [hold](src/network/economy/payload/flight.rs)
updates after mining and before remote interpolation. This applies to
both core ships and possessed carriers. In editor mode a player still
advances the hold and its guns, while bullets wait for physics to resume.
A piloted build tower runs in the building group after its power and
nitrogen update. The construction lock covers a single queue and its
ledger changes. Release it before resuming the group cursor. Detached
work from older saves is settled before the power and building passes.

A worker keeps its fractional construction time when the controller
changes. A processor takes the unit's current time on first control and
returns it on release. Switching workers keeps their counters separate.
Detaching a player releases the site reservation. Restoring a supported
command clears the old plan. A ship returning to BuilderAI instead keeps
that plan and can resume it after the pilot leaves. Even a unit with an
attack order [works on an existing plan](src/network/simulation/units/builder.rs)
before its controller selects the next action.

An [assistant](src/network/simulation/units/builder/leaders.rs) follows
the physical builder. It can select a nearby work site through the team
tree and independently track the nearest player who can build. That
player's active order takes precedence, including demolition. A tower
is identified by position and generation. A replacement does not
inherit the follower. The embedded unit retains its work timer through
changes of pilot and drops completed plans even when power is out. Each helper
spends its own time against the site's material ledger in its group turn.
The [finish packet](src/network/buildings/construction/work.rs) names
the last player-controlled builder to work on the site. This includes
an active turn at zero global or team speed. If there
was none, it names the unit or tower that finished the job. This reference
expires on replacement or reload. The ledger survives both JSON and
MSAV round trips.

Each site fixes its work time on creation. Speed, item payments and
refunds still use the current rules. JSON retains the original cost
multiplier. Native saves omit the cached time, so the reader takes the
multiplier in effect at load. Older JSON without this value follows
the same rule. A client reading a later snapshot can therefore compute
a different work time without changing the server's progress.

[Terrain changes](src/network/buildings/construction/terrain.rs) go through
the same live ore and spawn indexes for builders and world processors.
A floor placed with an editor plan retains its overlay. A processor
changing the floor clears it. Instant editor plans emit a single
`BeginPlace` with their configuration. JSON keeps sparse layer data
and live spawn order, including swap removal. MSAV and the join stream
store the seven native tile bytes where requested by any layer.
[Join reconciliation](src/network/session/replay.rs) applies changed
color and glyph configurations after any wall replacements.

[Sector cleanup](src/network/buildings/construction/terrain/sector.rs)
retains the overlay during floor conversion. Local losses use a rounded
tile circle and protect the precise world radius of surviving cores.
The presence of either replacement floor enables both conversions in
that circle. Capturing a sector tests each floor independently. The
index accumulates exposed types at load and on block changes. A floor
edit alone leaves it unchanged. JSON also saves the observed types.

[World entities](src/network/simulation/environment.rs) share an update
cursor across fires, puddles, weather and launch payloads. A removal moves
the last member into the vacated slot. Effects added during the pass can
act before the units move. The [group index](src/state/strategy/sync.rs)
maps hazards to tiles only while live. JSON and MSAV restore the group
order independently of the periodic snapshot order. JSON also carries
the next entity ID, including IDs consumed by transient objects such as
the coordinate target of a new logic controller. An older save starts
from the IDs reserved by its restored entities. The environment for
solar panels, thermal generation and fire rates uses the opacity sample
from the start of the pass.

[Building activity](src/network/buildings/activity.rs) walks the live group
once for production, energy, heat, transport, payloads, defense, processors
and construction sites. Each slot samples consumption before calling its
controller. An empty construction site leaves this group on its first
update. Its tile and last efficiency sample are still available to logic
and saves. [The dispatch audit](src/network/buildings/activity/audit.rs)
accounts for all 447 blocks in both profiles. [Logic programs](src/network/simulation/logic/processors.rs)
load before the first turn so that one processor can access another. A
processor spends its prior instruction budget and accrues the next one
once per building update, even with a variable delta. [Item updates](src/network/economy/active.rs)
read the tile at its turn. A delivery can wake a sleeping belt and append
it to the current frame. Removing an idle belt moves the group's last
member into its slot. Both operations can change which producer fills a
core first. Removal at or before the current slot also moves the cursor
back one step. New instances registered during the pass can run immediately.
To prevent a nonterminating sequence of world edits, Oxide allows up to
one extra visit per map cell beyond the initial group size. No tile guard
or group lock crosses an update callback.

A heat relay reads each neighbour's output and records the return paths
it sees **before** updating that neighbour. A neighbour on the same
update stack can still have a partial set of inputs. Changes later in
the frame must leave earlier reads intact. Afflict and Malign use the last
heat sample for consumption, then read a new one on their building
turn, even while disabled. They advance incoming conductors through
the same [heat network](src/network/economy/heat.rs) as crafters.
[The persistent trie](src/network/economy/heat/seen.rs)
shares unchanged branches between relays. A JSON save writes each shared
branch once. The decoder accepts only backward references with decreasing
split bits, bounding the depth by the width of a packed position.

Generic crafters use one cursor for a finished item and the periodic
transfer of an item from storage. They share the world's ordered
[neighbour lists](src/network/economy/heat/contacts.rs) with the heat
simulation. The first scan orders existing buildings by identity, then
new neighbours append in placement order. A replacement triggers a fresh
scan before it joins. Every transfer still checks the live footprint and
team. An unlinked bridge also follows this order. Its incoming links
exclude a face by the touching cell, even when the neighbour's center
lies on a different row and column. A pump uses the remaining pressure
after each transfer to calculate its next one. The same contact list
serves drills, separators, generator waste outlets, sandbox sources,
plastanium terminals, mass drivers and unloading points. The optional
`terrain.heat.outputs` array stores these orders for buildings outside
the heat network. Older readers can continue to validate the original
`sites` array. Loading an older checkpoint rebuilds missing lists.

A [JSON checkpoint](src/network/buildings/activity/checkpoint.rs) stores
the resulting order, sleeping positions and partial idle timers when
the default registration order would lose state. Saving reconciles a
private copy with the tiles. On restart each updating building must
appear exactly once with the correct generation. Only a plain belt
or conduit may carry an idle timer, and a suspended construction site
may occupy a sleeping slot. The next pass starts at slot zero. Native
MSAV files and old checkpoints rebuild this group from the map.

[Tileable displays](src/network/buildings/logic_io/display.rs) link
four-way neighbours from the same team on a pending panel's turn. A
removal schedules each adjacent panel. Until the next link operation,
logic sees the old dimensions and writes to the prior root's queue.
Each panel retains its own queue across a split. Display layouts, drawing
commands and operation counters are transient.

[Plan previews](src/network/wire/previews.rs) follow the wall clock while
paused. The server commits an incoming group on the first sync at least
100 ms after the first fragment. Repeated sends use a fresh server group
number and up to 75 plans per packet. A player retains the preview across
unit changes. Disconnecting or loading a new map discards it. Previews
never enter the construction queue, checkpoints or MSAV.

[Session input](src/network/session/input.rs) rechecks the world and
player under the same lock as the simulation and campaign transitions.
A respawn can change the unit ID. A replacement connection can reuse
the UUID. The confirmed player ID and UUID must both match. Registration
and teardown also take the lock. [Presence](src/network/session/presence.rs)
owns the matching-session check, disconnect frames, announcement and
release of control. Only a confirmed session can announce a departure.
A stale task cannot remove a newer pilot with the same UUID. Direct
socket writes happen after release.

In the dedicated executable, the console, command socket and TUI read
completed steps from `GameState.world_ticks`. The listener runs the world.
`TickEngine::start_loop` remains available to library users with their
own entity manager. A status report samples completed steps and wall time
together. Pauses and a stopped host contribute no completed steps.

The world loop advances [SimulationClock](src/state/clock.rs) only for active simulation frames. It records gameplay ticks separately from the timer clock. The wall-clock scheduler and the dashboard's counters do not supply either gameplay value. Pauses reset the frame baseline so the next update excludes time spent waiting. The one-second headless frame count also runs while paused. The TPS byte in `StateSnapshot` reports the last completed window, capped at 255.

The world has one logic random stream for all processors. `op rand` draws a double from that stream. The join stream, `StateSnapshot` and the optional `logic_random` checkpoint field carry the same two words. Weather scheduling and combat use independent streams.

[Decimal tags](src/engine/arc_number.rs) use the same reader for saved
time and decimal processor literals. MSAV restores the round clock from
the rounded `tick` tag. The wave timer follows `wavetime` independently.
The process timer starts at zero and survives a native load or map change.
JSON checkpoints retain both double-precision clocks. A process timer
ahead of the round tick goes into `carried_timer_time` instead of
`timer_time` so earlier builds can read the file. They fall back to
the round tick in that case. The reader rejects conflicting clocks.

[Checkpoint code](src/network/wire/persistence.rs) accepts Oxide JSON revisions 1–15. New snapshots use revision 15 and compact JSON. The reader accepts both compact and indented files. Whitespace in saved strings is preserved. If both interval fields are absent, the earlier single simulation time supplies both clocks. The persistence worker serializes captured state and replaces the destination atomically. Explicitly named JSON slots belong to a base map. The worker checks the originating world and load generation at the final rename. A map switch commits the candidate checkpoint before publishing the new world or disconnecting clients that were still loading. Failed writes keep the previous round live.

[Map selection](src/network/wire/bootstrap/checkpoint/maps.rs) reads the
optional `map_start` record in revision 15 before choosing dimensions.
It distinguishes the embedded world from a registered MSAV, including the
two worlds that use the historical `maze` key. The console, game-over timer
and startup share the [catalog](src/engine/map_catalog.rs). A checkpoint
can select only an exact catalog key or an opaque archive number. An
explicit operator path comes from the CLI. The byte count and CRC32 detect
changed inputs. Native loads, external hot hosts and explicit startup maps
use immutable local files in `match-bases/`. A map swap commits its base
with the new checkpoint. Startup retains the verified file before accepting
connections. Supplying it again reuses an identical copy or creates a new
generation if the previous copy went missing or changed.

A server may save while paused before the first unit turn. Some cropped
maps still contain a core avatar at its original coordinates. For an
outlying position or a legacy entity class, the [native reader](src/engine/msav_roundtrip/import.rs)
checks the original map's avatars by class, unit type, team, coordinates
and serialized ID when available. Each matching record admits only one
body. Without the source, the normal bounds and class checks still apply.
The first active unit turn removes a core avatar without its player.

Archived sectors have their own identity and exclude
`map_start`. A named load decodes one JSON document, selects that
document's base and uses its dimensions to validate the tile, entity and
fog records. Older slots without a recorded base continue to use the
configured map and must match its name if present.

A live unit’s explicit controller survives a checkpoint even if an old
rally is still in the order table. For an ambiguous active target,
[the loader](src/network/wire/persistence.rs) checks field presence
against the same bytes after validating the order. Only units without
a recorded authority inherit command control. A player ID still expires
with its session. [Unit factories](src/network/economy/factories.rs)
apply rallies only to commandable passengers.

The [world entity limit](src/state/mod.rs) applies to the combined native MSAV and network entity lists on both read and write. JSON allows up to 50,000 entries each for top-level units, player profiles and launch payloads. A passenger belongs to the carrier record. Profile counts include disconnected visitors across map changes. The writer checks the same limits as the reader before replacing a checkpoint, including separate limits for puddles, fires, flags and rules. Older readers cannot restore more than 4,096 units or 1,024 profiles.

Native payloads contain no unit IDs. [World restoration](src/network/world.rs) reserves saved IDs before walking nested units and buildings to allocate missing ones. A carried factory can hold a reference to a product that is already active. JSON tracks that reference on the flying factory with `carried.released` and on a placed passenger with `restored_activity.live_output`. Placing the factory or handing the passenger to a belt keeps the same unit. A drop from a carrier gives it a new ID in its existing update and sync slots. An MSAV reload creates a separate passenger, just as the JAR does.

The [round handler](src/network/runtime/rounds.rs) runs with the game
sockets. [End conditions](src/network/simulation/outcome.rs) record a
winner and wake the handler between frames. It consumes one queued map
or consults the configured rotation when the queue is empty. For a
reload it sends the map announcement before `UpdateGameOver` and arms
a wall-clock timer bound to the current world generation. A stop or
manual host invalidates that timer. An empty rotation closes the game
with kick reason 4. A managed campaign stays open to accept sector
commands. Embedders without a host task still receive the winner directly.

[Dedicated server settings](src/state/administration/hosting.rs) persist in the administration file. Empty-room pause ownership and the native save timer belong to each running world. The simulation checks the timer before applying the pause. [Native rotation](src/network/wire/persistence/autosave.rs) captures a consistent MSAV at that boundary. One native job may wait for the shared writer, which checks the same generation as JSON before committing and only then retires old files in the dedicated directory. The original JSON autosave uses its independent wall clock. Restoring that slot preserves the managed campaign ledger.

The [operator journal](src/console/journal.rs) shares tracing events and
command replies with the [optional console](src/console/socket.rs). A
dedicated thread owns the log file. Its queue holds 2,048 entries. Producers
never wait on disk and the launcher reports overflow on shutdown. The
socket uses its own 512-entry broadcast channel and a loopback-only
listener. A new binding drops the previous session. Operator commands
enter the same handler as standard input. File and socket settings reach
these tasks through a watch channel separate from game state.

[Team queues](src/engine/world_stream/plans.rs) use the save's temporary
content table when restored. The raw codec retains the input bytes. A
modern load clears each named team and takes the first plan per position.
V3 appends every record and stores integer configs. Queue growth is bounded
by the aggregate map tile limit. The 1,000 initial slots only limit the
reservation. Project the map and live queue under the same
[registry](src/engine/world_stream/entity_content.rs) before sending them.

The [tile loader](src/network/wire/persistence.rs) validates the live range
of each saved rotation. Sorters and gates use four side bits. Payload
routers can transiently reach direction 4. A disabled derelict carrier may
still hold a unit from the old team. In JSON, a present null status duration
represents a permanent effect from a native sector. Missing duration fields
keep their legacy defaults. A wave passenger acquires a unique entity ID
on deployment. Its placeholder ID can be zero while carried.
Native saves and JSON follow the live unit group order, including the
last member replacing a removed one. Both retain velocity for the next
movement step. A detached snapshot without a live group uses ID order.
A [temporary registry](src/engine/world_stream/entity_content.rs) resolves
saved names before the simulation takes ownership of a map. This includes
team plans, controller orders and stances, building tails, logic objects
and [nested cargo](src/engine/save_io/nested.rs). Internal payloads have no
length prefix. Decode them with the enclosing record’s depth limit and
registry. Drop the cached body if it still contains foreign IDs or if
a carried conveyor advanced while loading. Native conveyor reads use the
saved consumption sample and boost for one step at the profile speed.
JSON checkpoints resume the already decoded lane positions.

MSAV stores connected core avatars alongside autonomous units. A body
marked `spawnedByCore` without a player despawns on update. The six ship
types also occur without this flag. JSON keeps player profiles separate
from the unit group and accepts older units without an origin flag.

[Restored unit activity](src/network/units/activity.rs) holds the native
trigger and mining tile between the read and the next controller update.
A cold entity rebuilds its weapon mounts. A trigger by itself therefore
cannot arm those mounts. The unit component validates the inherited
mining tile on update and yields to new controller orders. A paused
checkpoint keeps the recorded activity in the optional JSON field
`restored_activity`.

A passenger leaves the unit group while its processor clock is paused.
The optional `restored_activity.logic` preserves aim, boost, mining and the
processor's build credit alongside the movement in `stored_order`. On
release the controller follows the passenger's new ID. The next update
checks the processor's building generation before spending any time.
JSON restoration discards references to vanished targets but retains
their last coordinates. MSAV records the processor position and starts
a fresh controller with the native defaults.

[Rule metadata](src/network/units/rules/metadata.rs) validates client display
settings, mission text, tags and research hints through the same assignments
for operator edits and persisted rules. Research hints are independent of
server unlocks. Only fresh maps infer Erekir from the scorching environment.
Discovery advertises the effective rules and mode name. Map rotation keeps the
configured preset. PvP auto-pause counts confirmed players on active teams.

[Live edits](src/network/runtime/rules.rs) validate and encode a candidate
before storing the override and broadcasting the frame. Each
[override](src/state/administration/overrides.rs) commits under the same
lock as player records. If the file replacement fails, both the live rules
and the previous override stay in effect. Team assignment
replaces the complete table. The administration file records that choice
in `replace_team_rules`. Pre-0.5 files and `rules teams` apply a partial
update. Team zero gets ordinary defaults when explicitly present, including
an empty object. An absent team zero disables both placement checks and
core protection. Map fields for removed teams cannot reappear when the
wire document is rebuilt.

[Waves](src/network/combat/enemy/deployment.rs) read spawn overlays in
map order. Active enemy cores supply separate attack origins when
`wavesSpawnAtCores` is on. Those origins follow live ownership and the
core rally point and never trigger a marker shockwave. The console
`spawn` command still accepts both kinds of coordinates.

[Map import](src/engine/world_stream/template.rs) retains only the
unchanged sections of the embedded network template across loads.
Each custom template is parsed independently. Every import decodes the
incoming map and validates the assembled network stream, including team
plans, entity framing, markers and custom chunks. Round setup reads the
metadata, remapped terrain, queues and exploration from a single bounded
decompression. A live [world transfer](src/network/buildings/construction.rs)
writes the terrain, queues, markers, exploration and rules together. The
encoder decodes the result and checks the rules, map boundaries, team
queues and trailing sections before any player receives the stream.

[Fresh generation](src/engine/map_filters/mod.rs) runs before core registration and spawn selection on fresh MSAV maps. The raw decoder stays independent of generation. The revision 15 optional `terrain_seed` field reconstitutes the base layers of standalone games, then the host restores saved terrain edits and live buildings. Older checkpoints use the unfiltered original. Campaign archives and native saves already contain the generated layers. [Slot restore](src/network/wire/bootstrap/checkpoint.rs) prepares a candidate world like startup and retires the old generation only after a successful write.

[Campaign transitions](src/network/wire/bootstrap/campaign.rs) use the same
publication boundary. A live sector owns its core inventory. Inactive bases
keep their balances, research payments, attacks and freight in the
[host checkpoint](src/state/campaign.rs). Each departure references an
immutable MSAV relative to that checkpoint. Unpublished files are removed
on failure. Older slots can still refer to previously published generations.
The local campaign JAR supplies verified-version map and schematic entries
through a bounded ZIP reader. No Java process runs on the host.

[Sector stock](src/state/campaign/stock.rs) keeps the original bounded
`items` vector. A linked container can take stacks above the nominal core
capacity while incineration is enabled. The optional `overflow` vector in
revision 15 stores that excess only on full slots. A transfer or payment
clamps the affected slots, and a return clamps the entire balance to the
current core capacity. A production turn also clamps zero-rate slots once
the sector has taken a production sample. Attacked sectors skip production.

[Landing rates](src/state/campaign/shipping.rs) are read lazily when a
landing pad or an import statistic first needs them. A turn refreshes an
existing table in planet index order. A supply cut at a higher index
can remain invisible until the next turn. Named checkpoints keep this
table. A cold start clears it and keeps the per-item timers. Changing the
active sector or its suppliers refreshes a previously read table.

A [landing reservation](src/network/buildings/landing/shipping.rs)
tracks a building generation for the priority exchange. On removal the
final selection decides whether to retain its rank for the next pass.
The landing RPC targets the original cell. Only the pad occupying that
cell can begin a descent, using its own selected item and timer.
[Carried pads](src/network/buildings/landing/carried.rs) keep the same
building identity. The first payload update changes the callback target
to the empty tile. Dropping the pad rebinds it to the landing site.
An existing descent can complete in the hold when payload updates
are enabled. All pads in that frame share a single import timer update.

[Research funding](src/state/campaign/research/funding.rs) builds one donor
table per purchase in numeric sector order. It includes every available
base on the planet, even empty bases. Arc's table traversal determines
which proportional shares, rounded up, fit in the remaining bill. The
active core pays last. Stable sector indices stand in for JVM identity
hashes across process restarts. Existing payments keep their saved balances.

[Launch payloads](src/state/launch.rs) are world entities (class 15).
The MSAV and initial NetworkIO streams use [one codec](src/engine/msav_roundtrip/launch.rs).
The host JSON also stores the transient smoke timer. During a live sector
switch, the server writes the entity region before settling the departing
group's freight. The restored sector can therefore deliver a saved legacy
flight again. The checkpoint reader distinguishes objects and legacy tile
arrays before deserializing numeric keys in sector statistics.

[Status discovery](src/network/simulation/campaign.rs) records effects
separately from research nodes. First applications queue typed unlock
packets in observation order. Immunity and explicit removals are silent.
A subsequent world transfer includes only the research tree in the rules.

[Map counters](src/network/simulation/statistics.rs) use the default team
at event time. Save13 carries GameStats for one sector, including the
placement and destruction tables used by objectives. [Planet history](src/state/campaign/statistics.rs)
belongs to the host's JSON checkpoint and accumulates over multiple
visits. Only a managed campaign records it. A completed order contributes
once. Instant floor painting records the block left on the tile. Reversing
a paid construction records the construction site. An aircraft is counted
on impact. Creating a payload directly with world logic bypasses production.

[Sector statistics](src/state/campaign/shipping.rs) use one clock for all
active campaign maps and a sampling timestamp per sector. In-process travel
and named slots retain the rolling windows. On startup the saved fractional
means seed the 60 slots, preserving import cooldowns and discarding pending
requests and counters. Each subsequent sample replaces one slot in order.

[Serpulo generation](src/engine/serpulo/mod.rs) projects the sector grid,
carves paths and rivers, deposits resources and places damaged designs in
schematic order. [Generated campaigns](src/network/wire/bootstrap/campaign/generated.rs)
build an MSAV in memory and use the normal decoder. Building config handlers
run after footprint registration, with only the endpoints present when a
node was placed. The initial archive goes through the same commit path as a
preset. A return uses the archived terrain and live state.

[Native saves](src/engine/msav_roundtrip.rs) use the Mindustry format. Starting from a map applies the game preset and map overrides. Resuming a native match preserves its saved rules and wave state. Before publishing a replacement, [world bootstrap](src/network/wire/bootstrap.rs) prepares the candidate and the client stream. The two-client recovery test checks a truncated input and repeated restores on the existing connections.

[World bootstrap](src/network/wire/bootstrap.rs) indexes the origins of map
buildings and the occupied cells of live structures before publication.
[Placement](src/network/buildings/placement.rs) and destruction maintain
these links as the map changes. Empty overrides hide the original terrain
without occupying a construction site. Dense grids for mining, navigation
and saves apply those overrides before live buildings. A single swept
movement can reuse cell queries. The next movement reads the current door
and construction state.

## Protocol contract

[Game sockets](src/network/listener/endpoints.rs) bind TCP first and use
its local address and actual port for UDP. Only an ephemeral request
retries on UDP conflicts. An explicit IPv6 binding accepts IPv6 only.
The separate LAN discovery receiver is active on wildcard IPv4 hosts
unless the game socket already occupies the multicast port. With no CLI override, the server reads the saved
port at startup and whenever it binds a new pair after `stop`. The console then runs a snapshot of
`startCommands`, including any changes for the following boot.

The [hosting service](src/network/listener/hosting.rs) owns the bound pair,
multicast task and accepted sessions. Under the world transition lock,
`stop` closes admission and signals every session. The command then drops
the lock and waits for socket owners before replying. A blocked download
gets five seconds to finish. When stopped, a command that can resume play
must acquire TCP and UDP on the selected port before consuming the map
queue. Only a successful world transition starts the listeners again.
The previous round owns automatic pauses for an empty room or missing PvP
teams. Stopping the host or publishing a replacement releases both. An
explicit pause survives a hot switch. A paused host still owns its sockets.

1. A packet has a fixed ID, direction, variant, priority, and transport. Do not reuse an S→C layout for C→S.
2. IDs come from the target JAR registry (`compat/<build>/packets.json`). Never from local enum order.
3. Field order and width are confirmed with `javap` + JAR `TypeIO`. `byte`/`short`/`int` are not interchangeable.
4. Each `TypeIO.writeObject` is one known tag + payload. Never concatenate `extra_data` or Building tails.
5. Block config, `Building.write` tail, `writeSync`, and `BuildPlan` config are separate domains.
6. Inbound decoders limit before allocate, validate IDs/counts/finite floats, and consume the payload exactly. Do not mutate the world mid-decode.
7. Player/Unit/Building references use the exact TypeIO codec, not bare IDs.
   [Registration](src/network/wire/registration.rs) leases a local slot and
   an independent signed ArcNet ID until TCP cleanup finishes. Only the
   latter binds a UDP endpoint. The player cap first applies when
   RegisterUDP promotes a socket to the ArcNet connection list. A full
   listener acknowledges registration over TCP and closes without
   publishing the endpoint. A peer already registered when the cap
   changes still reaches the separate player check on ConnectPacket.
   The TCP address is checked after the acknowledgement. A banned peer
   receives its kick before a UUID is required.
   [Name filters](src/state/administration/names.rs) compile on installation
   or reload and search the raw name. Nested lookarounds share a 2 MiB
   compilation budget and up to 128 assertions including word boundaries.
   Conditions independent of captures record one bit per byte position
   over the full input. [Backreferences](src/state/administration/names/look/captures.rs)
   track the last complete span of each referenced group. The compiler
   measures [lookbehind windows](src/state/administration/names/pattern/window.rs)
   before it simplifies the groups. Paths at the same offset and state
   with identical registers merge when no nested condition can publish
   a capture. Other paths use a bounded [stack of alternatives](src/state/administration/names/look/captures/queue.rs)
   in pattern order and check for cycles on the current path. A completed condition commits its captures before
   the caller checks its polarity. Later alternatives and search starts
   can read them until this name check ends. Exceeding a search budget
   rejects this attempt without a ban or an IP cooldown.
   [Console lookups](src/state/administration/roster.rs)
   track confirmation and swap removal independently of the sorted
   dashboard. Repeat confirmations keep their slot. A replaced socket
   can only release its own registration.
   [Operator kicks](src/network/runtime/moderation.rs) keep the final
   notice with the lease. The session writer sends the notice followed
   by the kick reason even when older updates fill the outbound queue.
   Sessions share the registry across world
   changes and skip occupied actor IDs on admission. When a native map
   arrives later, the [importer](src/engine/msav_roundtrip/import.rs)
   assigns fresh IDs only to conflicts with live reservations. It collects
   all saved IDs before choosing replacements. Plans, processor variables,
   memory, stored payloads and unit orders use the same translation.
   Snapshots and player control use game entity references throughout the
   session.
   [World entry](src/network/units/respawn/joining.rs) reserves a team and
   the owner of the stream when the connection is accepted. The reservation
   has no collision body, builder or combat target. The first confirmation
   activates the profile under the map transition lock. A replacement
   connection retires pending and active owners under that same lock.
   A map switch removes each pilot from the roster while the new stream
   loads. Confirmation restores the player and any elapsed respawn delay.
   A living pilot starts the new map with 60 ticks left. An ordinary
   `/sync` keeps both the player and the controlled unit. During either
   transfer a connected client may ping, query status and send snapshots.
   The acknowledgement belongs to the connection. A map switch accepts
   camera input only until confirmation. Other actions wait for a fresh
   packet in the new world.
   A new ship starts with launch velocity and reloading weapons. Cursor
   samples taken before it existed stay on the player. Its first control
   packet can aim the mounts even if the client's unit ID still differs.
8. The [RPC manifest](compat/160.9/rpc.json) records all 166 generated remote calls, including numbered variants. [Transport](src/network/outbound.rs) uses the 51 UDP flags in [the registry](src/network/protocol.rs) for live replies and broadcasts. UDP carries the serializer body only. A failed datagram falls back to framed TCP. Initial join replay and critical construction transfers stay ordered on TCP.
   The [packet codec](src/network/codec.rs) checks the serialized object
   against the 25,000-byte ArcNet client buffer. It accounts for LZ4 expansion
   independently of the writer's 32,767-byte payload limit.
9. [Ingress](src/network/session/ingress.rs) checks registered packet directions before decompression. A client sending a server-only packet loses the TCP connection. ArcNet discards an invalid UDP datagram separately. Before the first confirmation only six high-priority types reach the session. For an unregistered ID the server records the ID, peer, phase and length. By default TCP closes and UDP drops only the offending datagram. The existing `config strict false` setting preserves the previous log-and-continue policy for well-formed unknown packets. ArcNet reserves byte 254 for five framework messages with exact lengths.
   [Item requests](src/network/wire/transfer/actions.rs) resolve the building
   origin and check interaction range before consulting the action filter.
   The filter sees the original stack. The inventory RPC carries the unit's
   withdrawal limit or the building's accepted deposit. Only the amount
   moved changes the stock. The generated forwarder also relays requests
   that return early without a validation error.
10. A baseline change needs an explicit version plus new JAR, hash, registry, and fixtures.
11. On a fresh play, apply the `Gamemode` preset, then the map's explicit fields, then the dedicated server's global overrides. The world stream, `SetRules` and save must expose the same `Rules`. Preserve the configured `initialWaveSpacing` on the wire even when `Logic.play` derives a countdown of twice `waveSpacing`. Both peers execute world processors. Local `setrule` edits go into subsequent joins and saves. Only explicit global updates such as operator changes and invasions require a full rules broadcast.
12. Interpolated `writeSync` fields (drill `progress`/`warmup`, conveyor items) are gameplay state.
13. Entity and state snapshots default to 50 ms. Both official profiles default to 200 ms, selectable at runtime with `config snapshotInterval 200`. [Periodic batches](src/network/wire/snapshots.rs) share one serialization per world, deadline and visible team. The simulation prepares them at the end of an update even when paused. A session reads the latest published batch and checks its revision before writing each frame. Combat, repairs and logic record [changed positions](src/state/strategy/health.rs) in their source world. The [health poll](src/network/buildings/health.rs) reads current values after 500 ms, at most 100 pairs per reliable call. Destruction still broadcasts immediately. The [sync group](src/state/strategy/sync.rs) records entry and swap-removal across players, units, puddles, fires and weather. Two other independent orders determine the join and MSAV sections. `Groups.all` contributes hazards, weather and launch payloads first. `Groups.unit` follows in simulation order, including living pilots and falling aircraft. Optional revision 15 metadata restores the first two group orders over actual saved entities after a restart. The order of unit records restores the third group. Finish the current visible entity before flushing a batch over 800 bytes. A hidden list follows the same order and is sent separately, subject to the ArcNet receive limit. Block correction remains at **6 s**. At join, after a map change or during `/sync`, the client receives a complete block replay over TCP before it subscribes to periodic datagrams. Do not speed snapshots to hide rollback.
14. A loaded building is simulated on one authoritative path only.
15. Client prediction is not authority. New or changed predicted block behaviour needs a test spanning **> 360** game ticks and crossing a `BlockSnapshot`.
16. Domain services never treat TypeIO tag 5/14 as a raw ID.
17. Every construction path runs the post-placement hook.
18. Reactor heat/warmup must not appear as cryofluid in `LiquidModule`.

Sandbox preset (target bytecode): `infiniteResources`, `allowEditRules`, `waves=true`, `waveTimer=false`. Builds complete immediately when `infiniteResources` is set.

Conveyor: Rust keeps FIFO front at index 0; the official client treats `ids[len-1]` as front — reverse on serialize.

NuclearReactor (JAR): 30 thorium / 30 liquid; one thorium every 360 ticks; heat `fullness * 0.02`; cool 0.5 per cryo; overheat `heat >= 0.999`; explosion radius 19 tiles, damage 5000.

## Legacy `DynamicTile` fields

Until subclass-typed state exists:

| Domain | Field | Meaning |
|---|---|---|
| Electrolyzer 200 / AtmosphericConcentrator 201 | `liquid_inventory` | authoritative per-liquid storage; primary fields mirror water (200) or nitrogen (201) |
| Turrets 349–376 with a firing pattern | `production_progress` / `ammo_units` / `stored_item` / `stored_amount` | Reload counter, total ammunition and a view of the active stack. `turret.magazine` holds ordered ammunition by item. Rotation and continuous beam length live in `turret`. |
| All buildings | `modifiers` | Time scale, remaining duration, disabling processor and visibility flags belong to the building instance. Both base codecs write them between the module data and the subclass body. |
| Grid consumers | `modifiers.power_ready` | In the shared building pass the input check precedes consumption. The next graph uses that sample and the current output space. JSON retains the sample. A new or natively loaded instance starts with no admission. |
| Batteries 306 and 307 | `modifiers.storage_efficiency` / `power_stored` | Charging changes the energy and the saved PowerModule fraction. The two consumption bytes stay at their native values until a payload update. Beam nodes still have an active building turn. |
| Parallax 356 and Segment 359 | `turret.rotation` / `production_progress` | Beam heading and the Segment reload counter. Only the angle persists in MSAV. Target locks are transient. |
| Mend and overdrive projectors 245–248 | `building_data` | `Projector` holds heat, phase heat, charge and the item clock. It reads legacy `transport_progress`, `output_liquid_amount`, `production_progress` and `ammo_units` on first use. Only heat and phase heat enter the subclass body. |
| Force projector 249 | `building_data` / `production_progress` / `transport_progress` / `ammo_units` / `output_liquid_amount` | `Force` holds the broken flag, sampled consumption and last booster time. The four floats store buildup (including negative remainders), radius scale, warmup and phase heat in wire order. On import, older JSON uses the config tag as the broken flag and the mass driver angle as elapsed boost time. Its default 90° value is ambiguous and treated as unused. |
| Regen projector 253 | `building_data` / `production_progress` / `transport_progress` / `ammo_units` | `Regen` records the last scan, power eligibility and sampled efficiencies. The three floats hold phase-fabric time, warmup and accumulated warmup time. That last clock can exceed 1,000 ticks and is independent of ammunition limits. Native saves reset these local clocks. [JSON saves](src/network/combat/checkpoint/healing.rs) retain repairs due at the next unsuppressed update and the remaining duration of suppression. A queued repair follows its cell even after a change of owner. |
| Shockwave tower 254 | `building_data` / `production_progress` / `transport_progress` | `Shockwave` stores the previous power sample, efficiencies and scan time. The two floats track charge and heat. Native saves contain only the base modules and restart with a randomized charge. JSON checkpoints preserve all three clocks. |
| MemoryCell 435 / MemoryBank 436 / WorldCell 444 | `memory` / `building_data` | The numeric vector accepts older checkpoints. Each sparse `Memory` entry overrides its address with a typed object, including explicit null. |
| Reactors 315 and 316 | `building_data` / `production_progress` / `output_liquid_amount` | `LiveGenerator` keeps the last power and efficiency samples. The two legacy slots mirror the fuel clock and the thorium reactor’s temperature or the impact reactor’s warmup. |
| ItemSource 412 | `transport_progress` / `unloader_offset` | emit counter / round-robin |
| HeatSource 418 | `production_progress` / `transport_progress` / `output_liquid_amount` | Craft fraction, warmup and heat output. The heat network also reads the output via `mass_driver_rotation`. The [checkpoint reader](src/network/wire/persistence.rs) accepts up to the source's rated output here and finite nonnegative heat for conductors 206–208. Their combined input can exceed a single source. |
| Generic and attribute crafters 181–192, 195–197, 199, 211, 330 and 332 | `building_data` / `production_progress` / `liquid_inventory` | `Craft` retains fractional progress, warmup, sampled efficiency, fractional item output and neighbor selection. Elapsed ticks remain available to older checkpoints. The native tail stores progress and warmup, plus the cultivator padding. |
| Generators 308–314 and 320–322 | `building_data` / `production_progress` / `liquid_inventory` | `LiveGenerator` retains the last power sample, fuel time, warmup and modifiers. Native saves keep the production factor and signed burn fraction. Legacy saves retain the remaining fuel ticks. |
| Separators 193 and 194 | `building_data` / `production_progress` | `Separator` preserves fractional progress, warmup, the next weighted draw and the dump cursor. Native saves include the seed from revision 1. Older checkpoints retain elapsed ticks. |
| Thermal production 200–208, 210 and 212–215 | `building_data` / `mass_driver_rotation` | `Craft` stores heat separately from progress and warmup. `Conductor` retains direct inputs for older readers and mirrors its output to the legacy field. Shared edges and rotation determine delivery. [Heat contacts](src/network/economy/heat/contacts.rs) retain neighbour order and the upstream conductors visible at each read. |
| Reactors 323 and 324 | `building_data` / `output_liquid_amount` / `transport_progress` / `liquid_inventory` | `LiveGenerator` tracks efficiency, heat, warmup and instability. Separate tanks store coolant and neoplasm. The native tails keep each reactor’s own progress fields. |
| Pumps 283–285, 295, 329 and 331 | `building_data` / `liquid_inventory` / `power_stored` | Pump efficiency, warmup and the sand consumption clock survive JSON checkpoints. The native body has separate liquid tanks, power status where applicable and no progress tail. |
| Radar 251 | `production_progress` / `building_data` | Saves and snapshots share the discovery progress. `Radar` retains smoothed power and the last announced radius between updates. |
| Light 420 | `light_color` | Raw RGBA8888 including transparent black. |
| LaunchPad 426/427 | `production_progress` / `building_data` | Elapsed launch ticks and sampled efficiency. The launch counter persists from MSAV revision 1. |
| LandingPad 428 | `building_data` / `config` | Selected item and independent incoming item, arrival clock, water use, priority and cooldown. Older JSON with only a priority starts idle. |
| Door 228/229 | `building_data` | Last successful manual or logic toggle, in world ticks. |
| Door 228/229 / AutoDoor 239 | `door_open` | `Building.checkSolid() == !open`; tap-toggle (228/229) and AutoDoor proximity (239) |
| AutoDoor 239 | `production_progress` | Time of the last scan on the simulation clock. A disabled door keeps this timestamp. The constructor consumes a random draw before the building replaces the timer. |
| ShieldWall 244 | `shield` / `production_progress` / `transport_progress` | remaining shield, cooldown ticks and current power efficiency. Only shield is part of the subclass sync tail. |
| Turret (logic control, H18) | `logic_control` | World aim, firing request and optional legacy unit ID. The timer in `turret.control.logic_time` determines expiry. |
| Drills 325–328 and 337–338, crushers 333–334 | `production_progress` / `transport_progress` / `building_data` | Progress then warmup. `Drill` stores consumer state, dump cursor and timers. Single floor-ore stacks use `stored_item` and `stored_amount`, mixed stacks use `inventory`. Crushers have no extra native tail. |
| BeamDrill 335–336 | `transport_progress` / `production_progress` / `liquid_inventory` | Elapsed time then warmup. Separate tanks hold required and optional liquids. `stored_liquid` mirrors the current tank. |
| Duct 272–276 and router 266/267 | `stored_item` / `stored_amount` | One item from the base ItemModule. Ducts accept `transport_progress` down to −1 on the input tick. |
| Mass driver 271 | `mass_driver_rotation` / `mass_driver_waiting` / `mass_driver_incoming` / `building_data` | Angle and shooter order. The driver retains reload fraction, state, output cursor and release timers. `production_progress` mirrors remaining reload ticks. The receiver drains `mass_driver_incoming` from older checkpoints. New cargo travels on bullet 112, stored once in the optional revision 15 `driver_bolts` list. MSAV omits transient bullets. |
| Unloader 270 | `transport_progress` / `building_data` | Accumulated time, next material and neighbor service order. Filters come from the TypeIO config. |
| Ducts 272–278, 280 and 298 | `building_data` / `duct_rec_dir` / `transport_progress` / `unloader_offset` | Entry side, accumulated time, output cursor and partial stack unloading. Duct bridge 277 retains its timer in `production_progress`. The two directional bridges rebuild feeder slots from live links. |
| Router and distributor 266, 267 | `building_data` / `stored_item` / `transport_progress` | Each item type has its own output cursor. The last input identifies a returning overflow gate. JSON also stores ordered adjacent origins. Native loads rebuild the list from complete footprints, and removal reindexes the remaining peers before a replacement is appended. |
| Bridges 262, 263, 293, 294 | `building_data` / `inventory` | Link state, warmup, activity, ingress and a separate timed buffer on 262. Older conveyor queues migrate on first use. |
| Junction 261 | `building_data` / `junction_items` | Four independent queues of absolute entry times, mirrored to relative delays for older JSON readers |
| Stack conveyor 259/279 | `stack_state` / `stack_link` / `stack_cooldown` / `building_data` | Live dock role, source position, remaining reeling time and the plastanium output cursor. The package lives in `conveyor_items`. The role is derived from adjacent belts. |
| Cargo loader 281 | `stored_amount` | Tethered manifold ID, or −1 while waiting |
| Incinerators 198, 209 | `building_data` | Sampled consumption and heat. JSON preserves the ramp, while native saves omit the transient temperature. |
| Conduits 286–288 and 296 | `production_progress` | Simulation clock at the last pressure step. JSON retains this interval. MSAV starts the timer at zero. |
| Liquid routers, containers and tanks 289–291 and 299–301 | `building_data` | Reuses the ordered perimeter origins of `Router` for pressure equalization. Item cursors remain empty. The liquid quantities live in the usual liquid module. |
| Cargo unload point 282 | `config` / `stored_item` / `ammo_units` | Item selection, legacy item ID and stale flag |
| Conveyor | `conveyor_items` | FIFO `(item, progress)` with front at index 0. `BuildingData::Belt` stores lateral offsets and admission state. Its transient `clog_heat` controls the impulse on grounded units and resets on load. |
| Payload conveyors / routers 398-401 | `payload_progress` / `payload_rotation` / `stored_amount` | Global clock phase, cargo angle and legacy incoming direction plus one. The lane stores the last step, receipt step, animation and logic override in `building_data`. |
| Payload facilities 402-409, 416-417 | `building_data` / `payload` / `payload_rotation` | Motion vector, held cargo and angle. The launcher keeps its own queue and turret. Deconstructors distinguish inbound and active payloads, track elapsed work in `payload_progress` and use `payload_accum` for each material’s outstanding refund. |
| Battery / BeamNode 306-307 and 317-318 | `power_stored` / `building_data` | The graph and diodes update the fractional status and derive the stored energy from it. Direct writes to the legacy energy field are recognized on the next read. Beam ray targets follow the four cardinal directions independently of explicit power-node links. Only active targets lose a stale ray. |
| Payload unloader 409 | `output_liquid_amount` | Last energy extraction, the value returned by the unloader's power production query. |
| Payload loaders 408-409 / constructors 406-407 | `production_progress` | Export flag for loaders or elapsed construction time. |
| UnitFactory 377-379 / 386-388 | `config` | During campaign placement [the host](src/network/economy/factories/technology.rs) selects the first researched plan. An explicit integer of −1 keeps a configurable factory idle after reload. [Live selections](src/network/wire/tile_config.rs) keep the original index or unit until they have resolved progress and the current command. A processor copying a factory gets its plan index from `config()`. The `@config` sensor reads the unit instead. Fixed fabricators retry their single plan on update. |
| UnitFactory 377-379 / 386-388, Reconstructor 380-383 / 389-392 | `payload` | Holds the incoming or completed `UnitPayload` until `moveOutPayload` releases it. A [conveyor offer](src/network/buildings/payload_conveyor.rs) advances [production](src/network/economy/factories/production.rs) with the saved `modifiers.base_efficiency` before acceptance. Only the regular update samples power and consumes continuous inputs. |
| UnitFactory / Reconstructor / UnitAssembler / Module 393-396 | `payload_accum` | official `payVector.x`, `payVector.y` (length 2); empty means the origin |
| UnitFactory / Reconstructor / UnitAssembler / Module 393-396 | `payload_rotation` | official `payRotation` (degrees) |
| UnitAssembler 393-395 / Module 396 | `payload` / `payload_inventory` | one incoming UnitPayload/BuildPayload sliding to the centre; assembler stores deposited local plan stacks, while powered modules forward to their linked assembler |
| Liquid-fed Reconstructor 382-383 / 389-392 | `payload_progress` | efficiency of the last consumption pass (0..=1), including the tick that exhausts a tank. The construction timer is independent. |
| Reconstructor | `stored_amount` | legacy held-unit type + 1 marker; never authoritative for consumption or snapshot efficiency (use `payload`) |
| ConstructBlock 5..=20 | `production_progress` | `ConstructBuild.progress` (0..=1) |
| ConstructBlock 5..=20 | `stored_item` | `ConstructBuild.previous.id` (air = 0) |
| ConstructBlock 5..=20 | `stored_amount` | `ConstructBuild.current.id` |
| ConstructBlock 5..=20 | `payload_accum` | triples of accumulator / totalAccumulator / itemsLeft |
| ConstructBlock 5..=20 | `modifiers.site_cost_multiplier` | build cost multiplier for work time, optional in JSON and absent from MSAV |
| ConstructBlock 5..=20 | `modifiers.last_builder` | transient player-controlled unit or building for the finish packet |

## Recipe for porting a building

1. Pin class, ID, and revision on the target JAR.
2. Extract `updateTile`, accept/handle, config, and `write`/`read`; confirm wire with the JAR.
3. Put state and transition in the domain module. Do not reuse a field without updating the table above.
4. Integrate once in the scheduler and the accept boundary.
5. Add a byte-exact `writeSync` codec and a full TypeIO config case.
6. Add negative tests and, if the client predicts the block, a case spanning **> 360** game ticks and crossing a `BlockSnapshot`.
7. Complete the [applicable validation](CONTRIBUTING.md#validation), including the matching JAR smoke.
8. Record residual product limitations in [README.md](README.md), and located divergences in [gaps.md](gaps.md).

## Concurrency

- Do not hold `DashMap::Ref`/`RefMut` while querying or mutating another tile.
- Snapshot keys, drop guards, then apply.
- Do not take `persistence_lock` from a tick path that already holds it.
- Resolve destructive events after the domain transition.
- A tile in both `base_buildings` and `tiles` is simulated once.
  [Removal](src/network/buildings/placement.rs) retires the prebuilt copy
  with the live instance. A builder or tower completing the same plan
  creates a new live tile, even for a map building with no power module.
  [Checkpoint loading](src/network/wire/persistence.rs) restores damage on
  unedited map origins before normal play. It [converts compact records](src/network/buildings/construction/replacement.rs)
  into live inventory, power and turret modules once. A complete topology
  masks missing origins. Legacy overlays retain unchanged map buildings.

Enforced by `tools/dashmap_guard` (DM001–DM005) and `tools/architecture_guard.sh`.

## Explicit debt

- `DynamicTile.config` still shares a physical type with legacy tails.
- `listener` / `economy` remain large; extraction belongs in an explicit architecture task.
- A router or crafter between existing neighbours can choose a different port than the reference JVM. See [gaps.md](gaps.md).
- Product gaps (Erekir, units, projectiles, AI): [README.md](README.md).

## Minimum evidence for a wire change

Exact payload fixture; decode with the JAR class and `handled()` when safe; framing test (packet ID, length, no trailing bytes); mutation cases (ally/enemy, range, replay); and the [Rust checks](CONTRIBUTING.md#validation). The label “byte-exact” requires the target JAR to have read the full fixture.
