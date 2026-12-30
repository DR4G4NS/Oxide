import arc.net.Client;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.entities.units.BuildPlan;
import mindustry.gen.*;
import mindustry.world.blocks.ControlBlock;
import mindustry.world.blocks.storage.CoreBlock;

/** Same live player as seen by the pilot and by the peer dismantling its tower. */
final class SmokePilot {
    private static final int SITE=(45<<16)|100, CORE=(40<<16)|100, SHARD=(53<<16)|100;
    private static final int OUTPOST=(60<<16)|100;
    private int takeover;
    private static void outpost(int team){
        var b=Vars.world.build(OUTPOST);
        if(b==null || b.block!=Blocks.coreShard || b.team.id!=team ||
           b.health!=b.maxHealth || !b.team.cores().contains((CoreBlock.CoreBuild)b))
            throw new AssertionError("missing captured core for team "+team+" got "+b);
    }
    private final Path folder;
    private final String me,peer,pilot;
    private final boolean owner,builder,loss,returning,dock,editor,select;
    private int forwarded,selections;
    private static final int BELT=(49<<16)|100;
    private int frozen,copper,lateVault,belt=-1;
    private static final int COLOR=0x524ce2ff, GLYPH=29;
    private final boolean terrainReturn;
    private int edits, afterEdits;
    private float editedAt=-1;

    private static void terrain() {
        var floor=Vars.world.tile(49,100);
        var glyph=Vars.world.tile(50,100);
        if(floor.floor()!=Blocks.coloredFloor || floor.extraData!=COLOR ||
           floor.block()!=Blocks.conveyor || glyph.overlay()!=Blocks.characterOverlayGray ||
           (glyph.overlayData & 255)!=(GLYPH | 192) || glyph.block()!=Blocks.vault)
            throw new AssertionError("editor layers "+floor.floor()+"/"+floor.extraData+"/"+floor.block()+
                " "+glyph.overlay()+"/"+glyph.overlayData+"/"+glyph.block());
    }
    private float resumedAt=-1;
    private final Environment environment;

    private static final class Environment {
        final Set<Integer> players=new TreeSet<>(), before=new TreeSet<>(), rejected=new TreeSet<>(),
            removed=new TreeSet<>(), respawned=new TreeSet<>(), after=new TreeSet<>();
        final java.util.Map<Integer,Integer> pilots=new java.util.HashMap<>();
        int changes, initial, waiting, returned;
        static final int flare=3005205, oct=3005207, dagger=3005208;
        static final int left=3005198, right=3005199;
        int drowned, submerged, pairImpacts, separated;
        final int[] descent={0,0};
        final float[] lowest={2f,2f};
        int landed, steered, repelled;
        float leftmost=Float.POSITIVE_INFINITY;
        boolean loaded, ordered;

        void inspect(Unit unit,int index){
            int expected=index==0?flare:oct;
            if(unit==null || unit.id!=expected || unit.type.id!=(index==0?15:24) || unit.team.id!=(index==0?1:2) ||
               unit.health!=-11.5f || unit.elevation<=0 || unit.stack.item.id!=3 || unit.stack.amount!=7)
                throw new AssertionError("flight "+expected+" body "+unit);
            if(index==0){
                leftmost=Math.min(leftmost,unit.x);
                if(!loaded && (unit.x!=670f || unit.vel.x!=.125f || unit.elevation!=.79f))
                    throw new AssertionError("expected rightward motion before command "+unit.x+" "+unit.vel);
            }
            if(index==1){
                var payloads=((Payloadc)unit).payloads();
                if(!loaded && (unit.x!=820f || unit.vel.x!=-.125f || unit.elevation!=1f))
                    throw new AssertionError("Oct moved before resume "+unit.x+" "+unit.vel);
                if(unit.shield<4200 || payloads.size!=1 ||
                   !(payloads.first() instanceof mindustry.world.blocks.payloads.UnitPayload p) ||
                   p.unit.type.id!=7 || p.unit.shield!=-84.25f)
                    throw new AssertionError("changed Oct cargo or shield "+unit.shield);
            }
            if(unit.elevation<lowest[index]){
                if(loaded)descent[index]++;
                if(index==0 && unit.vel.x<-.5f && unit.x<660f)steered++;
                if(index==1 && unit.vel.y>.4f && unit.y>808f)repelled++;
                lowest[index]=unit.elevation;
            }
        }

        void world(){
            if(Vars.world.tile(102,99).overlay()!=Blocks.spawn || Vars.state.rules.waveTeam.id!=5 ||
               Vars.state.rules.dropZoneRadius!=18f)throw new AssertionError("missing drop zone");
            Unit swimmer=Groups.unit.getByID(dagger);
            if(swimmer==null || swimmer.type!=mindustry.content.UnitTypes.dagger ||
               swimmer.tileOn()==null || swimmer.tileOn().pos()!=BELT ||
               swimmer.drownFloor()==null || swimmer.drownFloor().id!=21)
                throw new AssertionError("missing submerged Dagger");
            checkContact(Groups.unit.getByID(left),Groups.unit.getByID(right));
            inspect(Groups.unit.getByID(flare),0);
            inspect(Groups.unit.getByID(oct),1);
            loaded=true;
        }

        void checkContact(Unit a,Unit b){
            if(a==null || b==null || a.type.id!=23 || b.type.id!=23 ||
               a.team.id!=3 || b.team.id!=3 || a.elevation!=b.elevation ||
               a.y!=500f || b.y!=500f)
                throw new AssertionError("lost pair "+a+" / "+b);
            if(!loaded){
                if(a.x!=500f || b.x!=512f)throw new AssertionError("pair moved before resume");
            }else if(a.x<490f && b.x>522f){
                float gap=b.x-a.x;
                if(gap>43.21f || Math.abs(a.x+b.x-1012f)>.01f)
                    throw new AssertionError("contact gap "+gap+" at "+a.x+", "+b.x);
                separated++;
            }
        }

        boolean message(Object packet){
            if(packet instanceof CommandUnitsCallPacket move){
                move.handled();
                if(move.unitIds.length!=1 || move.unitIds[0]!=flare || move.posTarget.x!=490f ||
                   move.posTarget.y!=805f || !move.finalBatch || ordered)
                    throw new AssertionError("unexpected flight command");
                ordered=true;
            }else if(packet instanceof SetRulesCallPacket edit){
                edit.handled();
                if(++changes>2 || edit.rules.env!=(changes==1?0:1))
                    throw new AssertionError("unexpected environment "+edit.rules.env);
            }else if(packet instanceof UnitEnvDeathCallPacket death){
                death.handled();
                if(death.unit==null||!before.contains(death.unit.id)||!rejected.add(death.unit.id))
                    throw new AssertionError("unexpected rejection "+death.unit);
            }else if(packet instanceof UnitDeathCallPacket death){
                death.handled();
                if(death.uid!=dagger || changes!=0 || drowned!=0)
                    throw new AssertionError("unexpected drowning "+death.uid);
                drowned=1;
            }else if(packet instanceof UnitDestroyCallPacket death){
                death.handled();
                if(death.uid==dagger){
                    if(changes!=0 || drowned!=1)throw new AssertionError("wrong drowning order");
                    drowned=2;
                    return true;
                }
                if(death.uid==left || death.uid==right){
                    if(changes!=0 || pairImpacts>=2 || death.uid!=(pairImpacts==0?left:right))
                        throw new AssertionError("duplicate or reversed contact removal "+death.uid);
                    pairImpacts++;
                    return true;
                }
                if(death.uid==flare || death.uid==oct){
                    if(changes!=0 || landed>=2 || death.uid!=(landed==0?flare:oct))
                        throw new AssertionError("wrong impact order or duplicate "+death.uid);
                    landed++;
                    return true;
                }
                if(!rejected.contains(death.uid)||!removed.add(death.uid))
                    throw new AssertionError("unexpected removal "+death.uid);
            }else if(packet instanceof PlayerSpawnCallPacket spawn && changes>0){
                spawn.handled();
                if(changes!=2||spawn.tile==null||spawn.tile.pos()!=CORE||spawn.player==null||
                   !players.contains(spawn.player.id)||!respawned.add(spawn.player.id))
                    throw new AssertionError("unexpected respawn "+spawn.player);
            }else return false;
            return true;
        }

        void observe(SmokeJoin1597.Entities frame){
            for(int i=0;i<2;i++){
                var wreck=frame.units.get(i==0?flare:oct);
                if(wreck!=null){
                    if(changes!=0)throw new AssertionError("returned after impact "+wreck.id);
                    inspect(wreck,i);
                }
            }
            var a=frame.units.get(left);
            var b=frame.units.get(right);
            if(a!=null || b!=null){
                if(changes!=0)throw new AssertionError("pair returned after impact");
                checkContact(a,b);
            }
            var swimmer=frame.units.get(dagger);
            if(swimmer!=null){
                if(changes!=0 || initial>0 || swimmer.type!=mindustry.content.UnitTypes.dagger ||
                   swimmer.team.id!=1 || swimmer.x!=392f || swimmer.y!=800f)
                    throw new AssertionError("unexpected Dagger "+swimmer);
                submerged++;
            }
            if(pairImpacts!=2 || a!=null || b!=null || drowned!=2 || swimmer!=null || landed!=2 ||
               frame.units.containsKey(flare) || frame.units.containsKey(oct))return;
            if(frame.players.size()!=2)return;
            if(!players.isEmpty() && !frame.players.keySet().equals(players))
                throw new AssertionError("players changed");
            if(changes==1 && frame.units.isEmpty()){
                for(var p:frame.players.values())if(p.unit()!=null || frame.shipRefs.containsKey(p.id))
                    throw new AssertionError("dangling player unit");
                waiting++;
                return;
            }
            if(changes==1 && waiting>0)throw new AssertionError("ship in unsupported environment");
            if(changes==2 && !java.util.Collections.disjoint(frame.units.keySet(),before))
                throw new AssertionError("old ship returned "+frame.units.keySet());
            if(changes==1 || frame.units.size()!=2){
                if(frame.units.size()>2 || returned>0)throw new AssertionError("unexpected fleet "+frame.units);
                return;
            }
            var seen=new TreeSet<Integer>();
            for(var player:frame.players.values()){
                var ship=frame.ownedShip(player,changes==0?initial==0:returned==0);
                if(changes==2 && pilots.computeIfAbsent(player.id,k->ship.id)!=ship.id)
                    throw new AssertionError("reassigned replacement for "+player.id);
                if(!seen.add(ship.id)||!ship.spawnedByCore||
                   ship.type!=((CoreBlock)Vars.world.tile(CORE).block()).unitType||ship.health!=ship.type.health)
                    throw new AssertionError("unexpected ship "+ship);
            }
            if(changes==0){
                players.addAll(frame.players.keySet());
                before.addAll(seen);
                if(before.size()!=2)throw new AssertionError("initial ship changed");
                initial++;
            }else{
                after.addAll(seen);
                if(after.size()!=2||!java.util.Collections.disjoint(after,before))
                    throw new AssertionError("resurrected ID or repeated spawning "+after);
                returned++;
            }
        }
    }
    final boolean rounds;
    private int round,seen,pvpTeam,expected,previousHull,liveHull,emptyRounds;
    private boolean observedEmpty;
    private int blocks, plasmaSamples, plasmaBlocks, armedMining;
    private String guardState = "missing";
    private int rainSamples, flameSamples, fireHits;
    private boolean lateRain,lateFire,lateDamage;
    private boolean frozenScrap,lateScrap,lateBelts,readyToFire;
    private int liveAmmo=20, priorBlocks;
    private float activeAt=-1;
    private int multiPacket,product;
    private boolean mobileRepair,mobileDamage,lateGun;
    private static final int DISABLED_GUN=(164<<16)|215, GUN_WALL=(164<<16)|230;
    private float disabledHit=-1;
    private int disabledSyncs;
    private static final int[] TIED = {(215<<16)|230, (210<<16)|225, (205<<16)|230, (210<<16)|235};
    private int siteEdits, siteHits;
    private int pressMask;
    private static final int PASSENGER=3005740;
    private float releasedAt=-1;
    private int releaseBlocks;
    private boolean latePassenger,releasePacket;
    private boolean lateProduct,lateBatch;
    private boolean observedIdle;
    private float first=Float.NaN,elapsed;
    private boolean lost,restored,rejoining;
    private int afterLoss,departed,disconnects,retired;
    private static final float damagedTower=171.25f;
    private int damageNotices;
    private boolean reclaim,releasing;
    private int reclaimed,released;
    private static final int WORK=(51<<16)|100;
    private int placed,broken;
    private int watch,original,replacement,spawns,waiting,post;
    private boolean ready,started,claimed,removed,rebuilt;
    private Throwable problem;
    private String last="none";
    private int afterExit,verifiedRosters;
    private boolean overlappingIds;

    SmokePilot(String[] args){
        folder=Path.of(args[2]);
        me=args[1].substring("pilot-".length());
        peer=me.equals("target")?"previous":"target";
        pilot=args[3];
        owner=me.equals(pilot);
        returning=args.length>4 && args[4].equals("return");
        environment=args.length>4 && args[4].equals("environment") ? new Environment() : null;
        rounds=args.length>4 && args[4].equals("rounds");
        dock=args.length>4 && args[4].equals("dock");
        select=args.length>4 && args[4].equals("select");
        editor=args.length>4 && args[4].equals("editor");
        terrainReturn=args.length>4 && args[4].equals("terrain-return");
        loss=returning || args.length>4 && args[4].equals("loss");
        builder=args.length>4 && args[4].equals("builder");
    }
    private void meet(String stage)throws Exception{
        Files.createFile(folder.resolve(stage+"-"+me));
        SmokeJoin1597.awaitGate(folder.resolve(stage+"-"+peer).toString());
    }
    private synchronized void until(String stage, BooleanSupplier done)throws Exception{
        long stop=System.nanoTime()+TimeUnit.SECONDS.toNanos(15);
        while(!done.getAsBoolean() && problem==null && System.nanoTime()<stop)wait(100);
        if(problem!=null||!done.getAsBoolean())throw new AssertionError(me+" awaiting "+stage+
            " elapsed="+elapsed+" watch="+watch+" rosters="+verifiedRosters+" last="+last+" claimed="+claimed+" removed="+removed+" rebuilt="+rebuilt+
            " waiting="+waiting+" spawns="+spawns+" replacement="+replacement+
            " pickup="+readyToFire+"/"+liveAmmo+"/"+lateBelts+" tie="+siteEdits+"/"+siteHits+" airborne="+mobileRepair+"/"+mobileDamage+"/"+lateGun+" disabled="+disabledHit+"/"+disabledSyncs+" exit="+releasePacket+"/"+releasedAt+"/"+latePassenger+" presses="+pressMask+" cargo="+lateScrap+"/"+lateProduct+"/"+lateBatch+
            " samples="+rainSamples+"/"+flameSamples+"/"+fireHits+"/"+armedMining+" last="+guardState,problem);
    }
    synchronized boolean lifecycle(Object packet) {
        if(dock && ready && packet instanceof UnitSpawnCallPacket spawn){
            try{
                boolean known=Groups.unit.getByID(PASSENGER)!=null;
                spawn.handled();
                spawn.handleClient();
                Unit guest=Groups.unit.getByID(PASSENGER);
                if(!known && guest!=null){
                    if(guest.type!=mindustry.content.UnitTypes.flare || guest.team.id!=1 || releasePacket)
                        throw new AssertionError("invalid passenger notification "+guest);
                    releasePacket=true;
                }
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(environment!=null && ready){
            try{
                if(environment.message(packet)){notifyAll();return true;}
            }catch(Throwable e){problem=e;notifyAll();return true;}
        }
        if(editor && ready && packet instanceof BeginPlaceCallPacket edit){
            try{
                edit.handled();
                if(edit.result==Blocks.conveyor)return true;
                if(edit.team.id!=1 || edit.y!=100 || !Vars.state.rules.editor ||
                   !(edit.result==Blocks.coloredFloor && edit.x==49 && Integer.valueOf(COLOR).equals(edit.placeConfig) ||
                     edit.result==Blocks.characterOverlayGray && edit.x==50 && edit.rotation==3 && Integer.valueOf(GLYPH).equals(edit.placeConfig)))
                    throw new AssertionError("unexpected terrain packet "+edit.result+" at "+edit.x+","+edit.y);
                edit.handleClient();
                if(++edits==2){
                    terrain();
                    editedAt=elapsed;
                    afterEdits=blocks;
                }else if(edits>2)throw new AssertionError("duplicate terrain placement");
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(editor && ready && packet instanceof SetRulesCallPacket mode){
            try{
                mode.handled();
                if(mode.rules.editor || resumedAt>=0 || frozen==0)
                    throw new AssertionError("unexpected editor rules");
                resumedAt=elapsed;
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(editor && packet instanceof SetPlayerTeamEditorCallPacket change){
            try{
                change.handled();
                if(owner || ++forwarded!=1 || change.player==null || change.player.id!=watch || change.team.id!=5)
                    throw new AssertionError("editor action reached the wrong recipient");
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(select && packet instanceof UnitBuildingControlSelectCallPacket changed){
            try{
                changed.handled();
                if(spawns!=1 || ++selections!=1 || !(changed.unit instanceof BlockUnitc source) ||
                   source.tile()==null || source.tile().pos()!=SITE ||
                   changed.build==null || changed.build.pos()!=SHARD)
                    throw new AssertionError("expected a spawn followed by Duo to Shard");
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(dock && packet instanceof SetTileCallPacket edit){
            try{
                edit.handled();
                if(edit.tile!=null){
                    if(edit.tile.pos()==GUN_WALL){
                        if(edit.block!=Blocks.thoriumWallLarge || edit.team.id!=5)
                            throw new AssertionError("invalid target for disabled Lancer");
                        edit.handleClient();
                    }
                    for(int i=0;i<TIED.length;i++){
                        if(edit.tile.pos()!=TIED[i])continue;
                        boolean remove=siteEdits==4;
                        if((remove ? 0 : siteEdits)!=i ||
                            (remove ? edit.block!=Blocks.air : edit.block!=Blocks.copperWall || edit.team.id!=5))
                            throw new AssertionError("tie edit "+siteEdits+" at "+i);
                        edit.handleClient();
                        siteEdits++;
                    }
                }
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(dock && packet instanceof BuildHealthUpdateCallPacket health){
            try{
                health.handled();
                for(int i=0;i<health.buildings.size;i+=2){
                    int pos=health.buildings.get(i);
                    if(pos==GUN_WALL){
                        float hp=Float.intBitsToFloat(health.buildings.get(i+1));
                        health.handleClient();
                        var wall=Vars.world.build(pos);
                        if(hp!=3165f || wall==null || wall.block!=Blocks.thoriumWallLarge ||
                            wall.team.id!=5 || wall.health!=hp)
                            throw new AssertionError("disabled Lancer damage "+hp);
                        if(disabledHit<0)disabledHit=elapsed;
                    }
                    if(pos==TIED[1] || pos==TIED[2])
                        throw new AssertionError("Duo hit the wrong wall "+pos);
                    if(pos==TIED[3]){
                        float hp=Float.intBitsToFloat(health.buildings.get(i+1));
                        health.handleClient();
                        var target=Vars.world.build(pos);
                        if(siteEdits!=5 || target==null || target.block!=Blocks.copperWall ||
                            target.health!=hp || hp<=0 || hp>=target.maxHealth)
                            throw new AssertionError("tie damage "+hp+" after "+siteEdits+" edits");
                        siteHits++;
                    }
                    if(pos!=((128<<16)|100))continue;
                    float hp=Float.intBitsToFloat(health.buildings.get(i+1));
                    // The Lancer deals 140 damage with a 0.25 building multiplier.
                    if(hp>=3200f || hp<=0f || (3200f-hp)%35f!=0f)
                        throw new AssertionError("unexpected laser damage "+hp);
                    health.handleClient();
                    var wall=Vars.world.build(pos);
                    if(wall==null || wall.block!=Blocks.thoriumWallLarge || wall.team.id!=2 || wall.health!=hp)
                        throw new AssertionError("laser health update was not applied");
                    mobileDamage=true;
                }
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if((environment!=null && environment.waiting>0) || ((dock || select) && replacement!=0) || (editor && post>0) ||
           (rejoining && reclaimed>0 && !releasing)){
            try{
                if(packet instanceof StateSnapshotCallPacket state){
                    state.handled();
                    if(Float.isNaN(first))first=state.waveTime;
                    elapsed=first-state.waveTime;
                }else if(packet instanceof BlockSnapshotCallPacket frame){
                    frame.handled();
                    var in=new DataInputStream(new ByteArrayInputStream(frame.data));
                    for(int i=0;i<frame.amount;i++){
                        int site=in.readInt();
                        var block=Vars.content.block(in.readShort());
                        var build=block.newBuilding().create(block,mindustry.game.Team.sharded);
                        build.readSync(Reads.get(in),build.version());
                        if(editor && site==BELT && resumedAt>=0 && elapsed-resumedAt>360){
                            if(block!=Blocks.conveyor || build.items.get(mindustry.content.Items.copper)!=3)
                                throw new AssertionError("conveyor did not retain its three incoming items");
                            if(!owner)belt=build.items.total();
                        }
                        if(editor && site==((51<<16)|100)){
                            if(block!=Blocks.vault || build.items.total()!=0)
                                throw new AssertionError("editor conveyor moved items "+build.items.total());
                            if(resumedAt>=0)lateVault++;
                        }
                        if(editor && site==((71<<16)|100)){
                            int count=build.items.get(mindustry.content.Items.copper);
                            if(block!=Blocks.vault || count!=build.items.total() || count<copper)
                                throw new AssertionError("invalid editor vault "+count);
                            if(resumedAt<0){
                                if(count!=0)throw new AssertionError("source ran in editor "+count);
                                frozen++;
                            }else copper=count;
                        }
                        if(dock && (site&65535)==100 && elapsed>360){
                            int lane=switch(site>>>16){
                                case 85->1;
                                case 94->2;
                                case 101->4;
                                case 108->8;
                                default->0;
                            };
                            if(lane!=0){
                                var holder=lane==1?Blocks.payloadConveyor:lane==2?Blocks.largeConstructor:Blocks.payloadSource;
                                var product=lane==4?mindustry.content.Items.coal:mindustry.content.Items.graphite;
                                int count=lane==4?6:lane==2?4:3;
                                if(block!=holder || build.enabled!=(lane==1 || lane==8) ||
                                    !(build.getPayload() instanceof mindustry.world.blocks.payloads.BuildPayload press) ||
                                    press.block()!=(lane==2?Blocks.multiPress:Blocks.graphitePress) || press.build.items.total()!=count ||
                                    press.build.items.get(product)!=count)
                                    throw new AssertionError("incorrect press in "+block+" lane="+lane+" at "+elapsed);
                                pressMask|=lane;
                            }
                        }
                        if(dock && site==DISABLED_GUN && disabledHit>=0){
                            checkDisabledGun(build,0f);
                            disabledSyncs++;
                        }
                        if(dock && site==((131<<16)|120)){
                            if(block!=Blocks.duo || build.team.id!=1)throw new AssertionError("mobile repair target");
                            if(build.health>100f && build.health<=250f)mobileRepair=true;
                        }
                        if(dock && site==((69<<16)|100)){
                            if(block!=Blocks.duo || build.health!=121.25f || build.team.id!=1)
                                throw new AssertionError("unexpected friendly plasma hit "+build.health);
                            plasmaBlocks++;
                        }
                        if(loss && site==SITE)outpost(2);
                        if(site==SITE){
                            int target=editor?5:mindustry.game.Team.sharded.id;
                            if(block!=Blocks.duo||build.health!=(loss?damagedTower:250f)||build.team.id!=target)
                                throw new AssertionError("tower team="+build.team.id+" hp="+build.health);
                            blocks++;
                        }
                    }
                    if(in.available()!=0)throw new AssertionError("trailing block state");
                }else return false;
            }catch(Throwable e){problem=e;}
            notifyAll();
            return true;
        }
        if(!loss)return false;
        try {
            if(packet instanceof BuildHealthUpdateCallPacket health){
                health.handled();
                for(int i=0;i<health.buildings.size;i+=2){
                    if(health.buildings.get(i)!=SITE)continue;
                    float hp=Float.intBitsToFloat(health.buildings.get(i+1));
                    if(hp!=damagedTower)continue;
                    if(!returning && ++damageNotices!=1)
                        throw new AssertionError("repeated turret health update");
                    health.handleClient();
                    if(Vars.world.build(SITE).health!=damagedTower)
                        throw new AssertionError("health did not reach turret");
                }
            }else if(packet instanceof BuildDestroyedCallPacket destroyed){
                destroyed.handled();
                if(takeover!=1 || destroyed.build!=Vars.world.build(OUTPOST))
                    throw new AssertionError("core removed out of order");
                destroyed.handleClient();
                if(Vars.world.build(OUTPOST)!=null)
                    throw new AssertionError("outpost did not detach");
                takeover=2;
            }else if(packet instanceof SetTileCallPacket set){
                set.handled();
                if(set.tile!=null && set.tile.pos()==OUTPOST){
                    if((takeover!=0 && takeover!=2) || set.team.id!=(takeover==0?3:2))
                        throw new AssertionError("outpost delivery order "+takeover);
                    set.handleClient();
                    outpost(set.team.id);
                    takeover++;
                }
                if(set.tile!=null && set.tile.pos()==CORE){
                    if(set.block==Blocks.air && !rejoining)lost=true;
                    else if(set.block==Blocks.coreNucleus && rejoining)restored=true;
                    else throw new AssertionError("unexpected core transition "+set.block);
                    set.handleClient();
                }
            }else if(packet instanceof PlayerDisconnectCallPacket leave){
                leave.handled();
                if(owner || leave.playerid!=watch || !lost || ++disconnects!=(restored?2:1))
                    throw new AssertionError("unexpected disconnect "+leave.playerid);
                leave.handleClient();
                if(!restored)departed=leave.playerid;
            }else if(packet instanceof UnitDespawnCallPacket despawn && lost){
                despawn.handled();
                if(!restored || disconnects!=2 || despawn.unit==null
                        || despawn.unit.id!=replacement || ++retired!=1)
                    throw new AssertionError("unexpected avatar retirement");
            }else return false;
        }catch(Throwable e){problem=e;}
        notifyAll();
        return true;
    }
    synchronized void spawn(PlayerSpawnCallPacket packet){
        if((returning || rejoining) && !restored){
            problem=new AssertionError("spawn without a core");
            notifyAll();
            return;
        }
        if(!ready||!claimed)return;
        try{
            packet.handled();
            if(rounds && round>0){
                // The regular delayed spawn is sent to both players.
                if(packet.player==null || packet.player.id!=watch)return;
                if(!observedEmpty || spawns!=round-1)
                    throw new AssertionError("early or duplicate reload spawn");
            }
            int spawnSite=select?SHARD:rounds && expected==5?(75<<16)|100:CORE;
            if(packet.player==null||packet.player.id!=watch||packet.tile==null||packet.tile.pos()!=spawnSite)
                throw new AssertionError("wrong core or player in respawn packet at "+packet.tile+" for "+packet.player);
            spawns++;
        }catch(Throwable e){problem=e;}
        notifyAll();
    }
    private void checkAuthor(Unit unit) {
        if(!(unit instanceof BlockUnitc proxy) || proxy.tile()==null || proxy.tile().pos()!=SITE ||
                proxy.tile().block!=Blocks.buildTower)
            problem=new AssertionError("builder reference did not resolve to the build tower");
    }
    synchronized void removed(DeconstructFinishCallPacket packet){
        if(builder && packet.tile!=null && packet.tile.pos()==WORK && packet.block==Blocks.copperWall){
            checkAuthor(packet.builder);
            broken++;
        }
        if(packet.tile!=null && packet.tile.pos()==SITE && packet.block==Blocks.duo)removed=true;
        notifyAll();
    }
    synchronized void rebuilt(ConstructFinishCallPacket packet){
        if(editor && packet.tile!=null && packet.tile.pos()==BELT){
            try{
                if(packet.block!=Blocks.conveyor || ++placed!=1 || !Vars.state.rules.editor)
                    throw new AssertionError("unexpected editor build");
                packet.handleClient();
                if(packet.tile.build==null || packet.tile.build.isAdded())
                    throw new AssertionError("editor placement entered the building group");
            }catch(Throwable e){problem=e;}
        }
        if(builder && packet.tile!=null && packet.tile.pos()==WORK && packet.block==Blocks.copperWall){
            checkAuthor(packet.builder);
            placed++;
        }
        if(removed && packet.tile!=null && packet.tile.pos()==SITE && packet.block==Blocks.duo)rebuilt=true;
        notifyAll();
    }
    synchronized void reset(){
        ready=false;
        seen=0;
        observedEmpty=false;
        previousHull=liveHull;
        liveHull=0;
        round++;
    }
    void beforeRoundConfirm(int port){
        if(round==0)return;
        if(Vars.player.unit()!=null || Vars.player.x!=0 || Vars.player.y!=0)
            throw new AssertionError("replacement map included a body or old position");
        try{
            meet("stream-"+round);
            if(owner)SmokeJoin1597.checkPlayers(port,0,"round-stream-"+round);
            meet("pending-"+round);
        }catch(Exception problem){
            throw new AssertionError("round stream barrier",problem);
        }
    }
    private static void checkDisabledGun(mindustry.gen.Building gun,float ready){
        if(!(gun instanceof mindustry.world.blocks.defense.turrets.Turret.TurretBuild lancer) ||
            gun.block!=Blocks.lancer || gun.enabled || gun.team.id!=1 ||
            lancer.rotation!=90f || lancer.reloadCounter!=ready || gun.efficiency!=0f)
            throw new AssertionError("disabled Lancer expected reload "+ready+" got "+gun);
    }
    synchronized void worldLoaded(){
        if(dock)checkDisabledGun(Vars.world.build(DISABLED_GUN),80f);
        if(environment!=null)environment.world();
        if(!rounds)return;
        var plans=mindustry.game.Team.sharded.data().plans;
        int index=0;
        for(var plan:plans){
            if(plan.x!=80+index%131 || plan.y!=40+index/131 || plan.rotation!=index%8 ||
               plan.block!=Blocks.sorter || plan.config!=Vars.content.item(index%22))
                throw new AssertionError("round="+round+" bad plan "+index);
            index++;
        }
        if(index!=(round<2?1301:0))throw new AssertionError("round="+round+" plans="+index);
        System.out.println("ROUND_PLANS "+round+" "+index);
        if(round==0)return;
        watch=Vars.player.id;
        if(Groups.sync.getByID(watch)==null)Groups.sync.add(Vars.player);
        expected=Vars.player.team().id;
        if(Vars.state.rules.pvp!=(round==1) || expected!=1 && (round!=1 || expected!=5))
            problem=new AssertionError("round="+round+" rules/stream team="+expected);
        if(round==1)pvpTeam=expected;
        ready=true;
        notifyAll();
    }
    synchronized void entity(SmokeJoin1597.Entities entities){
        if(!ready||problem!=null)return;
        try{
            if(environment!=null){environment.observe(entities);return;}
            if(dock){
                if(entities.fragments>1)multiPacket++;
                for(var u:entities.units.values()){
                    if(u.type!=mindustry.content.UnitTypes.flare)continue;
                    if(u.id!=PASSENGER || u.team.id!=1 || !readyToFire)
                        throw new AssertionError("unexpected unloaded Flare "+u);
                    if(releasedAt<0){
                        releasedAt=elapsed;
                        releaseBlocks=blocks;
                    }
                    if(elapsed-releasedAt>361)latePassenger=true;
                }
                var air=entities.units.get(3005705);
                if(air!=null){
                    if(!(air instanceof Payloadc carrier) || carrier.payloads().size!=8 ||
                        !(carrier.payloads().first() instanceof mindustry.world.blocks.payloads.BuildPayload held) ||
                        !(held.build instanceof mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild machine))
                        throw new AssertionError("missing carried deconstructor");
                    if(!(carrier.payloads().peek() instanceof mindustry.world.blocks.payloads.BuildPayload heldMaker) ||
                        !(heldMaker.build instanceof mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild maker))
                        throw new AssertionError("lost airborne factory");
                    if(!(carrier.payloads().get(2) instanceof mindustry.world.blocks.payloads.BuildPayload mend) ||
                        mend.block()!=Blocks.mender ||
                        !(carrier.payloads().get(3) instanceof mindustry.world.blocks.payloads.BuildPayload gun) ||
                        gun.block()!=Blocks.lancer ||
                        !(gun.build instanceof mindustry.world.blocks.defense.turrets.Turret.TurretBuild laser))
                        throw new AssertionError("lost mobile defenses");
                    if(!(carrier.payloads().get(4) instanceof mindustry.world.blocks.payloads.BuildPayload batch) ||
                        batch.block()!=Blocks.separator)throw new AssertionError("lost separator");
                    if(!(carrier.payloads().get(5) instanceof mindustry.world.blocks.payloads.BuildPayload line) ||
                        !(line.build instanceof mindustry.world.blocks.distribution.Conveyor.ConveyorBuild belt) ||
                        !(carrier.payloads().get(6) instanceof mindustry.world.blocks.payloads.BuildPayload packet) ||
                        !(packet.build instanceof mindustry.world.blocks.distribution.StackConveyor.StackConveyorBuild stack) ||
                        belt.len!=2 || stack.items.get(mindustry.content.Items.copper)!=4)
                        throw new AssertionError("lost transport cargo");
                    float front=Math.max(belt.ys[0],belt.ys[1]),rear=Math.min(belt.ys[0],belt.ys[1]);
                    if(activeAt>=0 && elapsed-activeAt>361 && front>.99f && Math.abs(rear-.6f)<.01f &&
                        stack.cooldown==0f)lateBelts=true;
                    int outputs=batch.build.items.total();
                    float supply=batch.build.liquids.get(mindustry.content.Liquids.slag);
                    if(elapsed>360 && outputs==4 && supply<0.0001f)lateBatch=true;
                    if(elapsed>360 && laser.reloadCounter>0 && laser.rotation!=90f)lateGun=true;
                    int refund=machine.items.get(mindustry.content.Items.copper);
                    if(!frozenScrap){
                        if(outputs!=0 || supply!=10f)throw new AssertionError("unexpected initial separator");
                        if(machine.progress!=0f || refund!=0 ||
                            !(machine.deconstructing instanceof mindustry.world.blocks.payloads.BuildPayload wall) ||
                            wall.block()!=Blocks.copperWall)throw new AssertionError("unfrozen cargo at join");
                        if(maker.payload!=null || maker.progress!=896f || maker.items.total()!=20)
                            throw new AssertionError("unexpected initial product");
                        // Conveyor.read performs a local update even when
                        // the server has kept the hold frozen.
                        float step=((mindustry.world.blocks.distribution.Conveyor)belt.block).speed*arc.util.Time.delta;
                        if(Math.abs(front-(.4f+step))>.005f || Math.abs(rear-step)>.005f ||
                            Math.abs(stack.cooldown-.85f)>.0001f)
                            throw new AssertionError("unexpected transport start "+front+"/"+stack.cooldown);
                        frozenScrap=true;
                    }
                    if(elapsed>360 && machine.deconstructing==null && refund==6)lateScrap=true;
                    for(Unit child:entities.units.values()){
                        if(child.type!=mindustry.content.UnitTypes.dagger || child.id==3005704)continue;
                        if(product!=0 && child.id!=product)throw new AssertionError("duplicate product");
                        product=child.id;
                        if(elapsed>360 && maker.items.total()==0 && maker.payload!=null &&
                            maker.payload.unit.type==child.type && child.team==air.team &&
                            child.within(air,30f))lateProduct=true;
                    }
                }
                var front=entities.weather.get(3005702);
                if(front!=null){
                    if(front.weather!=mindustry.content.Weathers.rain || front.life<=0 || front.opacity<.5f)
                        throw new AssertionError("lost rain state");
                    rainSamples++;
                    if(elapsed>360)lateRain=true;
                }
                var fire=entities.fires.get(3005703);
                if(fire!=null && fire.time>0){
                    if(fire.tile==null || fire.tile.pos()!=((90<<16)|60) || fire.lifetime!=24000f)
                        throw new AssertionError("lost fire state");
                    flameSamples++;
                    if(elapsed>360)lateFire=true;
                }
                var guard=entities.units.get(3005704);
                if(guard!=null)guardState=guard.x+","+guard.y+" hp="+guard.health+" shield="+guard.shield+
                    " burning="+guard.getDuration(mindustry.content.StatusEffects.burning)+" wet="+guard.getDuration(mindustry.content.StatusEffects.wet);
                if(guard!=null && guard.shield<500f && guard.getDuration(mindustry.content.StatusEffects.burning)>0){
                    if(guard.type!=mindustry.content.UnitTypes.dagger || guard.shield<0 || guard.health!=150f)
                        throw new AssertionError("unexpected fire damage");
                    fireHits++;
                    if(elapsed>360)lateDamage=true;
                }
                var hull=entities.units.get(3005700);
                if(hull!=null){
                    if(hull.type!=mindustry.content.UnitTypes.oxynoe || hull.team.id!=1 ||
                       hull.isShooting || hull.mounts[0].shoot || hull.mounts[1].shoot)
                        throw new AssertionError("idle Oxynoe targeted an allied building");
                    plasmaSamples++;
                    if(elapsed>360)observedIdle=true;
                }
                var miner=entities.units.get(3005701);
                if(miner!=null && miner.mineTile!=null){
                    if(miner.type!=mindustry.content.UnitTypes.gamma || miner.team.id!=1 ||
                       miner.mineTile.pos()!=((35<<16)|100))
                        throw new AssertionError("unexpected mining beam "+miner.mineTile);
                    if(miner.isShooting && (miner.mounts[0].shoot || miner.mounts[1].shoot))
                        armedMining++;
                }
            }
            if(loss && disconnects==1 && !rejoining){
                // The return client cannot start until the witness sees
                // three complete updates with only its own core ship.
                int id=Vars.player.id;
                boolean alone=entities.players.size()==1 && entities.players.containsKey(id)
                    && entities.shipRefs.size()==1 && entities.shipRefs.containsKey(id)
                    && entities.units.size()==1 && entities.units.containsKey(entities.shipRefs.get(id))
                    && !entities.units.containsKey(original);
                afterExit=alone?afterExit+1:0;
                notifyAll();
                return;
            }
            if(rejoining){
                if(entities.players.containsKey(departed) || entities.units.containsKey(original))
                    throw new AssertionError("retired entity reappeared");
                // A second ship with a fresh ID can evade checks on the old ID.
                // These players never leave a core unit in autonomous service.
                var linked=new TreeSet<>(entities.shipRefs.values());
                if(linked.size()!=entities.shipRefs.size())
                    throw new AssertionError("two players share a ship "+entities.shipRefs);
                for(var body:entities.units.values()){
                    if(body.spawnedByCore && !linked.contains(body.id))
                        throw new AssertionError("unowned ship "+body.id+" players="+entities.shipRefs);
                }
                if(!restored && entities.shipRefs.containsKey(watch))
                    throw new AssertionError("coreless reference to "+entities.shipRefs.get(watch));
                verifiedRosters++;
            }
            var player=entities.players.get(watch);
            if(player==null)return;
            var ship=entities.ship(player);
            var current=player.unit();
            if(rejoining && restored && entities.shipRefs.containsKey(watch)){
                current=ship=entities.ownedShip(player,replacement==0);
            }
            if((select || dock) && claimed && !(current instanceof BlockUnitc)){
                current=ship=entities.ownedShip(player,replacement==0);
                if(ship.id==original)throw new AssertionError("retired ship "+ship.id);
            }
            if(rounds && round>0){
                if(ship==null && current==null && seen==0){
                    if(player.team().id!=expected)throw new AssertionError("wrong team before spawn");
                    // Groups.sync writes the player before its newly added unit.
                    // The first reference can resolve on the next snapshot only.
                    for(var candidate:entities.units.values()){
                        if(!candidate.spawnedByCore || entities.controllers.get(candidate.id)!=Vars.player)continue;
                        if(!observedEmpty || liveHull!=0 || candidate.team.id!=expected)
                            throw new AssertionError("unexpected unlinked avatar "+candidate);
                        liveHull=candidate.id;
                        System.out.println("ROUND_BODY "+round+" id="+liveHull);
                    }
                    if(!observedEmpty && spawns==round-1){
                        observedEmpty=true;
                        emptyRounds++;
                        System.out.println("ROUND_WAITING "+round+" team="+expected);
                    }
                    return;
                }
                var core=Vars.world.tile(expected==5?75:40,100).build;
                if(ship==null||current==null||current.id!=ship.id||!ship.spawnedByCore||
                   ship.id==previousHull||ship.id==original||liveHull!=0 && ship.id!=liveHull||
                   player.team().id!=expected || ship.team.id!=expected || core.team.id!=expected ||
                   ship.type!=((CoreBlock)core.block).unitType||!ship.within(core,8f)||
                   ship.stack.amount!=0||ship.health!=ship.type.health)
                    throw new AssertionError("round="+round+" team="+expected+" ship="+ship+" control="+current);
                liveHull=ship.id;
                seen++;
            }else if(current instanceof BlockUnitc block){
                if(loss && !overlappingIds && entities.units.containsKey(current.id)){
                    overlappingIds=true;
                    System.out.println("LOCAL_PROXY_AND_UNIT "+current.id);
                }
                if(block.tile()==null||block.tile().pos()!=SITE||ship!=null||entities.shipRefs.containsKey(watch))
                    throw new AssertionError(
                        "unexpected control site="+block.tile()+" proxy="+current.id+" ship="+ship+" refs="+entities.shipRefs);
                if(lost)afterLoss++;
                if(editor){
                    if(player.team().id==5)post++;
                    else if(post>0)throw new AssertionError("editor owner reverted");
                }
                if(rejoining && reclaim){
                    if(released>0 || restored)throw new AssertionError("control returned after release");
                    reclaimed++;
                }else if(rejoining || waiting>0)throw new AssertionError("retained control of replacement");
                last=builder?"build-tower":"duo";
                claimed=true;
            }else if(current==null){
                if(loss && !rejoining && claimed)throw new AssertionError("premature loss of turret");
                if(ship!=null)throw new AssertionError("phantom core avatar");
                last="waiting";
                if(claimed && replacement==0)waiting++;
                if(rejoining && reclaimed>0){
                    if(!releasing)throw new AssertionError("lost control during coreless wait");
                    released++;
                }
            }else{
                if(loss && claimed && !restored)throw new AssertionError("avatar appeared before core returned");
                if(ship==null||ship.id!=current.id||!ship.spawnedByCore)throw new AssertionError("invalid player reference");
                last=ship.type.name+" id="+ship.id+" at="+ship.x+","+ship.y;
                if(!claimed){
                    if(select && ship.type!=mindustry.content.UnitTypes.gamma)
                        throw new AssertionError("expected the larger starting core "+last);
                    if(dock && ship.type!=mindustry.content.UnitTypes.incite)
                        throw new AssertionError("wrong initial ship "+last);
                    original=ship.id;
                    started=true;
                }else if(ship.id!=original){
                    int target=select?SHARD:CORE;
                    if(ship.type!=((CoreBlock)Vars.world.tile(target).block()).unitType ||
                        ship.health!=ship.type.health || ship.stack.amount!=0 ||
                        !ship.within(Vars.world.tile(dock?SITE:target).build,dock?0.1f:8f))
                        throw new AssertionError("invalid replacement "+last);
                    if(replacement!=0&&replacement!=ship.id)throw new AssertionError("changed ship twice");
                    if(dock && ship instanceof Payloadc incite && incite.hasPayload()){
                        if(incite.payloads().size!=1 ||
                            !(incite.payloads().first() instanceof mindustry.world.blocks.payloads.BuildPayload held) ||
                            held.block()!=Blocks.duo ||
                            !(held.build instanceof mindustry.world.blocks.defense.turrets.ItemTurret.ItemTurretBuild weapon))
                            throw new AssertionError("wrong pilot cargo");
                        liveAmmo=weapon.totalAmmo;
                        if(frozenScrap && !readyToFire){
                            if(liveAmmo!=20)throw new AssertionError("Duo started at "+liveAmmo);
                            readyToFire=true;
                            System.out.println("AIR_READY");
                        }
                        if(liveAmmo<20 && activeAt<0){
                            activeAt=elapsed;
                            priorBlocks=blocks;
                        }
                    }else if(dock && readyToFire)throw new AssertionError("lost pilot cargo");
                    replacement=ship.id;
                    post++;
                }
            }
        }catch(Throwable e){problem=e;}
        notifyAll();
    }
    private void stale(Client client,int sequence){
        var old=SmokeJoin1597.snapshot(client,sequence,0);
        old.unitID=original;
        old.x=660f;
        old.y=460f;
        client.sendUDP(old);
    }
    private void recover(Client client)throws Exception{
        if(owner){
            if(Vars.world.build(CORE)!=null || Vars.player.unit()!=null)
                throw new AssertionError("reconnect streamed a ghost core or avatar");
            outpost(2);
            Files.writeString(folder.resolve("return.id"),Integer.toString(Vars.player.id));
            Files.createFile(folder.resolve("return-ready"));
        }else{
            until("disconnect",()->disconnects==1 && afterExit>=3);
            System.out.println("PILOT_LEFT "+departed+" alone="+afterExit);
            SmokeJoin1597.awaitGate(folder.resolve("return-ready").toString());
        }
        synchronized(this){
            departed=Integer.parseInt(Files.readString(folder.resolve(pilot+".id")));
            original=Integer.parseInt(Files.readString(folder.resolve("avatar.id")));
            watch=Integer.parseInt(Files.readString(folder.resolve("return.id")));
            if(watch==departed)throw new AssertionError("reused player ID");
            if(!owner){
                var next=Player.create();
                next.id=watch;
                Groups.player.add(next);
                Groups.sync.add(next);
            }else if(Groups.sync.getByID(watch)==null)Groups.sync.add(Vars.player);
            ready=claimed=lost=rejoining=true;
        }
        until("no duplicate on rejoin",()->waiting>=8);
        meet("coreless");
        synchronized(this){reclaim=true;}
        meet("claim");
        if(owner){
            var control=new UnitControlCallPacket();
            control.unit=((ControlBlock)Vars.world.build(SITE)).unit();
            client.sendTCP(control);
        }
        until("new control while coreless",()->reclaimed>10 && blocks>0 && elapsed>361);
        synchronized(this){releasing=true;}
        meet("release");
        if(owner)client.sendTCP(new UnitControlCallPacket());
        until("null control releases the turret",()->released>=8);
        meet("released");
        if(!owner){
            var toggle=new TileConfigCallPacket();
            toggle.build=Vars.world.build((44<<16)|102);
            toggle.value=false;
            client.sendTCP(toggle);
        }
        until("single restored avatar",()->restored && spawns==1 && post>=8);
        meet("restored");
        if(!owner)until("retire restored ship at exit",()->retired==1);
        if(problem!=null||!client.isConnected()||spawns!=1||(!owner&&disconnects!=2))
            throw new AssertionError("duplicate or missing avatar",problem);
        System.out.println("SMOKE_OK core-restored client="+Version.buildString()+" owner="+pilot+
            " old="+original+" new="+replacement+" waiting="+waiting+" spawn="+spawns+
            " reclaimed="+reclaimed+" released="+released+" ticks="+(int)elapsed+" blocks="+blocks+" hp="+damagedTower+" captured="+Vars.world.build(OUTPOST).team.id+" rosters="+verifiedRosters);
    }
    void run(Client client)throws Exception{
        if(terrainReturn){
            if(Vars.state.rules.editor)throw new AssertionError("editor still active on rejoin");
            terrain();
            System.out.println("SMOKE_OK terrain-return client="+Version.buildString()+" layers=2");
            return;
        }
        if(returning){recover(client);return;}
        Files.writeString(folder.resolve(me+".id"),Integer.toString(Vars.player.id));
        meet("joined");
        var other=Player.create();
        other.id=Integer.parseInt(Files.readString(folder.resolve(peer+".id")));
        synchronized(this){
            // Unit controller sync uses Groups.player. PlayerSpawn instead
            // resolves its Entityc through the general sync group.
            if(Groups.player.getByID(other.id)==null)Groups.player.add(other);
            if(Groups.sync.getByID(other.id)==null)Groups.sync.add(other);
            if(Groups.sync.getByID(Vars.player.id)==null)Groups.sync.add(Vars.player);
            watch=owner?Vars.player.id:other.id;
            ready=true;
        }
        if(environment!=null){
            var env=environment;
            if(!env.loaded)throw new AssertionError("no world before flight");
            meet("flight");
            if(owner){
                var move=new CommandUnitsCallPacket();
                move.unitIds=new int[]{Environment.flare};
                move.posTarget=new arc.math.geom.Vec2(490f,805f);
                move.finalBatch=true;
                client.sendTCP(move);
            }else until("flight order",()->env.ordered);
            System.out.println("FALL_INITIAL");
            until("impact and two core avatars",()->env.initial>=5);
            if(env.descent[0]<2 || env.descent[1]<2 || env.steered<2 || env.repelled<2 || env.submerged<2 || env.separated<2)
                throw new AssertionError("missing flight updates "+java.util.Arrays.toString(env.descent)
                    +" steered="+env.steered+" repelled="+env.repelled+" minX="+env.leftmost+" elevation="+java.util.Arrays.toString(env.lowest));
            System.out.println("ENV_INITIAL "+env.before);
            until("both removed across a normal block sync",()->env.removed.equals(env.before)
                && env.waiting>=10 && elapsed>361 && blocks>0);
            System.out.println("ENV_WAITING "+env.removed);
            until("two respawns",()->env.respawned.equals(env.players)&&env.returned>=24);
            meet("returned");
            if(problem!=null||!client.isConnected())throw new AssertionError("environment change failed",problem);
            System.out.println("SMOKE_OK environment client="+Version.buildString()+" old="+env.before+
                " new="+env.after+" waiting="+env.waiting+" ticks="+(int)elapsed+" blocks="+blocks+
                " landings="+Environment.flare+","+Environment.oct+" descent="+env.descent[0]+","+env.descent[1]+" steered="+env.steered+" repelled="+env.repelled+
                " drowned="+Environment.dagger+" samples="+env.submerged+
                " contact="+Environment.left+","+Environment.right+" separated="+env.separated);
            return;
        }
        until("first ship",()->started);
        meet("first");
        if(owner){
            var tower=Vars.world.build(SITE);
            if(tower==null||tower.block!=(builder?Blocks.buildTower:Blocks.duo))
                throw new AssertionError("missing controlled building");
            var control=new UnitControlCallPacket();
            control.unit=((ControlBlock)tower).unit();
            client.sendTCP(control);
        }
        until("control",()->claimed);
        meet("control");
        if(editor){
            if(!Vars.state.rules.editor)throw new AssertionError("world is not in editor mode");
            if(owner){
                var action=new SetPlayerTeamEditorCallPacket();
                action.team=mindustry.game.Team.get(5);
                client.sendTCP(action);
            }
            if(!owner){
                var create=SmokeJoin1597.snapshot(client,1,1);
                create.selectedBlock=Blocks.conveyor;
                create.plans.clear();
                create.plans.add(new BuildPlan(49,100,0,Blocks.conveyor,null));
                client.sendUDP(create);
            }
            until("editor conveyor",()->placed==1);
            if(!owner){
                var paint=SmokeJoin1597.snapshot(client,2,1);
                paint.selectedBlock=Blocks.coloredFloor;
                paint.plans.clear();
                paint.plans.add(new BuildPlan(49,100,0,Blocks.coloredFloor,COLOR));
                paint.plans.add(new BuildPlan(50,100,3,Blocks.characterOverlayGray,GLYPH));
                client.sendUDP(paint);
            }
            until("editor terrain",()->edits==2);
            until("editor team across a normal block sync",
                ()->post>=10 && elapsed-editedAt>361 && blocks>afterEdits && frozen>0 && forwarded==(owner?0:1));
            terrain();
            System.out.println("EDITOR_FROZEN "+Version.buildString());
            until("production resumed",()->resumedAt>=0 && elapsed-resumedAt>361 && blocks>=2 && copper>0 && lateVault>0);
            if(!owner){
                var request=new RequestBlockSnapshotCallPacket();
                request.pos=BELT;
                client.sendTCP(request);
                until("editor belt storage",()->belt==3);
            }
            meet("checked");
            if(!client.isConnected()||spawns!=0||waiting!=0||problem!=null)
                throw new AssertionError("editor team lost its controller",problem);
            terrain();
            System.out.println("SMOKE_OK editor client="+Version.buildString()+" pilot="+watch+
                " team=5 forwards="+forwarded+" ticks="+(int)elapsed+" blocks="+blocks+" spawns="+spawns+
                " frozen="+frozen+" copper="+copper+" resumed="+(int)(elapsed-resumedAt)+" late=0 belt="+belt+
                " edits="+edits+" held="+(int)(resumedAt-editedAt));
            return;
        }
        if(rounds){
            for(int step=0;step<2;step++){
                final int next=step+1;
                System.out.println("ROUND_READY "+step+" "+Version.buildString());
                until("new map "+next,()->round==next && seen>=3 && spawns==next);
                meet("after-"+step);
            }
            if(problem!=null||!client.isConnected())throw new AssertionError("failed to reload",problem);
            System.out.println("SMOKE_OK rounds client="+Version.buildString()+" pvp="+pvpTeam+" survival="+expected+" resets="+round+" waiting="+emptyRounds);
            return;
        }
        if(select){
            if(owner){
                var action=new BuildingControlSelectCallPacket();
                action.build=Vars.world.build(SHARD);
                client.sendTCP(action);
            }
            until("spawn in the smaller core",()->replacement!=0 && selections==1);
            meet("selected");
            if(owner)stale(client,1);
            until("selected core across a normal sync",()->elapsed>361 && blocks>0 && post>10);
            meet("checked");
            if(!client.isConnected()||spawns!=1||selections!=1||waiting!=0||problem!=null)
                throw new AssertionError("invalid core selection spawns="+spawns+" selections="+selections+
                    " waiting="+waiting+" link="+replacement+" last="+last,problem);
            System.out.println("SMOKE_OK select client="+Version.buildString()+" owner="+pilot+
                " old="+original+" new="+replacement+" alpha ticks="+(int)elapsed+" blocks="+blocks+" spawns="+spawns);
            return;
        }
        if(dock){
            if(owner)client.sendTCP(new UnitClearCallPacket());
            until("undocked",()->replacement!=0);
            meet("undocked");
            if(owner){
                stale(client,1);
                var take=new RequestBuildPayloadCallPacket();
                take.build=Vars.world.tile(48,100).build;
                if(take.build==null || take.build.block!=Blocks.duo)throw new AssertionError("missing pickup");
                client.sendTCP(take);
            }
            until("docked across a normal sync",()->elapsed>361 && blocks>0 && post>10 &&
                observedIdle && plasmaBlocks>0 && plasmaSamples>=10 && armedMining>=10 &&
                lateBelts && liveAmmo<20 && blocks>priorBlocks &&
                disabledHit>=0 && elapsed-disabledHit>361 && disabledSyncs>0 &&
                siteHits>0 && mobileRepair && mobileDamage && lateGun && pressMask==15 && releasePacket && latePassenger && blocks>releaseBlocks &&
                lateBatch && multiPacket>0 && lateProduct && lateScrap && lateRain && lateFire && lateDamage && rainSamples>=10 && flameSamples>=10 && fireHits>=10);
            meet("checked");
            if(!client.isConnected()||spawns!=0||waiting!=0||problem!=null)
                throw new AssertionError("unexpected launch while docking",problem);
            System.out.println("SMOKE_OK dock client="+Version.buildString()+" owner="+pilot+
                " old="+original+" new="+replacement+" incite ticks="+(int)elapsed+" blocks="+blocks+" spawns="+spawns+
                " tieHits="+siteHits+" plasma="+plasmaSamples+" hp=121.25 miningFire="+armedMining+
                " rain="+rainSamples+" flames="+flameSamples+" hits="+fireHits+" copper=6 splitFrames="+multiPacket+
                " belt=2 stack=4 ammo="+liveAmmo+" active="+(int)(elapsed-activeAt)+" snapshots="+(blocks-priorBlocks)+
                " passenger="+PASSENGER+" visible="+(int)(elapsed-releasedAt)+
                " lineGraphite=3 producers=4/6/3 separator=4 factory="+product+" outputs=1 mobileRepair="+mobileRepair+" mobileDamage="+mobileDamage+
                " disabledLancer="+Vars.world.build(GUN_WALL).health+" after="+(int)(elapsed-disabledHit)+" syncs="+disabledSyncs);
            return;
        }
        if(loss){
            until("still controlling damaged Duo after core loss",()->lost && afterLoss>=4 && damageNotices==1 && takeover==3);
            meet("lost");
            if(owner){
                Files.writeString(folder.resolve("avatar.id"),Integer.toString(original));
                System.out.println("SMOKE_OK core-lost client="+Version.buildString()+" controlled="+afterLoss+" hp="+damagedTower);
            }else recover(client);
            return;
        }
        if(builder){
            if(owner){
                var create=SmokeJoin1597.snapshot(client,1,1);
                create.plans.clear();
                create.plans.add(new BuildPlan(51,100,0,Blocks.copperWall,null));
                client.sendUDP(create);
            }
            until("built by tower",()->placed>0);
            meet("built");
            if(owner){
                var dismantle=SmokeJoin1597.snapshot(client,2,2);
                dismantle.plans.clear();
                dismantle.plans.add(new BuildPlan(51,100));
                client.sendUDP(dismantle);
            }
            until("dismantled by tower",()->broken>0);
            meet("dismantled");
            if(spawns!=0||waiting!=0||placed!=1||broken!=1||problem!=null||!client.isConnected())
                throw new AssertionError("tower pilot lost control or duplicated work",problem);
            System.out.println("SMOKE_OK builder client="+Version.buildString()+" owner="+pilot+
                " tower="+SITE+" placed="+placed+" removed="+broken+" spawns="+spawns);
            return;
        }
        if(!owner)client.sendUDP(SmokeJoin1597.snapshot(client,1,2));
        until("vacant",()->removed && waiting>0);
        if(owner)stale(client,1);
        else{
            var place=SmokeJoin1597.snapshot(client,2,1);
            place.selectedBlock=Blocks.duo;
            place.plans.clear();
            place.plans.add(new BuildPlan(45,100,0,Blocks.duo,null));
            client.sendUDP(place);
        }
        until("new ship",()->rebuilt && replacement!=0 && spawns==1);
        meet("respawn");
        if(owner)stale(client,2);
        int before;
        synchronized(this){before=post;}
        until("stale motion rejected",()->post>=before+4);
        meet("verified");
        if(!client.isConnected()||spawns!=1||problem!=null)throw new AssertionError("respawn failed",problem);
        System.out.println("SMOKE_OK pilot client="+Version.buildString()+" owner="+pilot+
            " old="+original+" new="+replacement+" tower=duo waiting="+waiting+" spawn="+spawns+" rebuilt=true stale=true");
    }
}
