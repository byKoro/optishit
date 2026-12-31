import { BlockTypes, EntityTypes, ItemTypes, system, world } from "@minecraft/server";

system.runTimeout(() => {
    try {
        world.getDimension("overworld").runCommand("gamerule doMobSpawning false");
    } catch (_e) {
        // Ignora se gamerule ja estiver aplicado ou indisponivel no ambiente
    }

    const entidades = EntityTypes.getAll().map((e) => e.id).sort();
    const blocos = BlockTypes.getAll().map((b) => b.id).sort();
    const itens = ItemTypes.getAll().map((i) => i.id).sort();

    console.warn("OPTISHIT_REGISTRO:" + JSON.stringify({ entidades, blocos, itens }));
}, 20);
