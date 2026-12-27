import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.entities.abilities.*;

public final class ExportBarrierStats {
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
        System.out.println("# id unit slot radius regen maximum cooldown sides rotation angle x y width deflect reflect_building reflect_speed reflect_time missile_damage");
        for(var type:Vars.content.units()){
            for(int i=0;i<type.abilities.size;i++){
                var a=type.abilities.get(i);
                if(a instanceof ForceFieldAbility f){
                    write(type.id,i,f.radius,f.regen,f.max,f.cooldown,f.sides,f.rotation,0f,0f,0f,0f,0f,0f,0f,0f,0f);
                }else if(a instanceof ShieldArcAbility f){
                    if(f.whenShooting || !f.pushUnits || !f.pushDiffLayer)throw new AssertionError("conditional shield");
                    write(type.id,i,f.radius,f.regen,f.max,f.cooldown,0,f.angleOffset,f.angle,f.x,f.y,
                        f.width,f.chanceDeflect,f.reflectBuildingDamage,f.reflectVel,f.reflectTime,f.missileUnitMultiplier);
                }
            }
        }
    }
}
