import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.entities.abilities.*;

/** Initialized unit fields, including anonymous subclasses and hidden emitters. */
public final class ExportFieldStats {
    static int rows;
    static void write(Object... values){
        System.out.print(rows++);
        for(Object value:values)System.out.print("\t"+value);
        System.out.println();
    }
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        System.out.println("# id unit slot kind amount reload range maximum status duration percent same_type limit smart threshold strength downtime interval liquid drain x y");
        for(var type:Vars.content.units()){
            for(int i=0;i<type.abilities.size;i++){
                var a=type.abilities.get(i);
                if(a instanceof RepairFieldAbility f){
                    if(f.randDesync>0)throw new AssertionError("random initial healing clock");
                    write(type.id,i,0,f.amount,f.reload,f.range,0f,-1,0f,f.healPercent,f.sameTypeHealMult,
                        f.maxTargets,f.smartHeal,f.smartHealPercent,f.smartHealStrength,f.smartDowntime,f.smartInterval,-1,0f,0f,0f);
                }else if(a instanceof ShieldRegenFieldAbility f){
                    write(type.id,i,1,f.amount,f.reload,f.range,f.max,-1,0f,0f,1f,-1,false,0f,0f,0f,0f,-1,0f,0f,0f);
                }else if(a instanceof StatusFieldAbility f){
                    if(f.onShoot)throw new AssertionError("conditional field");
                    write(type.id,i,2,0f,f.reload,f.range,0f,f.effect.id,f.duration,0f,1f,-1,false,0f,0f,0f,0f,-1,0f,0f,0f);
                }else if(a instanceof RegenAbility f){
                    write(type.id,i,3,f.amount,0f,0f,0f,-1,0f,f.percentAmount,1f,-1,false,0f,0f,0f,0f,-1,0f,0f,0f);
                }else if(a instanceof LiquidRegenAbility f){
                    write(type.id,i,4,f.regenPerSlurp,0f,0f,0f,-1,0f,0f,1f,-1,false,0f,0f,0f,0f,f.liquid.id,f.slurpSpeed,0f,0f);
                }else if(a instanceof SuppressionFieldAbility f && f.active){
                    write(type.id,i,5,0f,f.reload,f.range,0f,-1,f.maxDelay,0f,1f,-1,false,0f,0f,0f,0f,-1,0f,f.x,f.y);
                }else if(a instanceof EnergyFieldAbility f){
                    if(!(f.targetAir&&f.targetGround&&f.hitUnits&&f.hitBuildings))throw new AssertionError("energy targets");
                    write(type.id,i,6,f.damage,f.reload,f.range,0f,f.status.id,f.statusDuration,f.healPercent,f.sameTypeHealMult,
                        f.maxTargets,false,0f,0f,0f,0f,-1,0f,f.x,f.y);
                }
            }
        }
    }
}
