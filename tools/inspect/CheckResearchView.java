package mindustry.ui.dialogs;

import arc.Core;
import arc.scene.Scene;
import arc.struct.Seq;
import java.lang.reflect.Field;
import mindustry.content.TechTree.TechNode;
import mindustry.core.Control;
import mindustry.game.Saves;
import mindustry.type.*;
import mindustry.ui.ItemsDisplay;

/** Renderless shell for calling the build's actual ResearchDialog entry
 * points. Only the widget constructors, layout and redraws are skipped.
 * The cache, withdrawal, View.spend, View.unlock, save and objective code
 * are the unmodified methods from the selected JAR. Test JVM only. */
public final class CheckResearchView extends ResearchDialog {
    private static final class NoScene extends Scene {
        @Override public void act(){}
    }
    private static final class NoDisplay extends ItemsDisplay {
        @Override public void rebuild(ItemSeq items, boolean[] shine){}
    }

    // The pinned test JDK can create an instance without running a graphical
    // constructor. No initialization of a renderer, textures or UI assets.
    private static <T> T shell(Class<T> type) throws Exception {
        var factory = sun.reflect.ReflectionFactory.getReflectionFactory();
        return type.cast(factory.newConstructorForSerialization(type, Object.class.getConstructor()).newInstance());
    }
    private final class Buttons extends View {
        @Override public void rebuildAll(){}
        @Override void rebuild(boolean[] shine){}
    }
    @Override void checkNodes(TechTreeNode node){}
    @Override void treeLayout(){}
    @Override void checkMargin(){}

    public static CheckResearchView make() throws Exception {
        var host = shell(CheckResearchView.class);
        Field roots = ResearchDialog.class.getDeclaredField("rootPlanets");
        roots.setAccessible(true);
        roots.set(host,new Seq<Planet>());
        Core.scene = shell(NoScene.class);
        host.itemDisplay = shell(NoDisplay.class);
        host.view = host.new Buttons();
        return host;
    }
    public static Control controls() throws Exception { return shell(Control.class); }
    public static Saves saves() throws Exception { return shell(Saves.class); }

    public void spend(TechNode project) {
        lastNode=project.rootNode;
        rebuildItems();
        if(!view.canSpend(project)) throw new AssertionError("disabled "+project.content);
        view.spend(project);
    }

    public boolean pay(TechNode project, Sector first, Sector second) throws Exception {
        lastNode=project.rootNode;
        rebuildItems();
        var field=items.getClass().getDeclaredField("cache");
        field.setAccessible(true);
        var order=new java.util.ArrayList<>();
        for(Object key:((arc.struct.ObjectMap<?,?>)field.get(items)).keys())order.add(key);
        if(!order.contains(first)||!order.contains(second))throw new AssertionError("missing donor");
        boolean reversed=order.indexOf(first)>order.indexOf(second);
        view.spend(project);
        return reversed;
    }
}
