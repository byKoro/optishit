import { BlockTypes, EntityTypes, ItemTypes, system, world } from "@minecraft/server";

// Separa o gamerule da coleta de registros em ticks distintos para evitar
// pico artificial no watchdog (o primeiro runCommand da sessao custa ~150 ms).
system.runTimeout(() => {
    try {
        world.getDimension("overworld").runCommand("gamerule doMobSpawning false");
    } catch (_e) {
        // Ignora se gamerule ja estiver aplicado ou indisponivel no ambiente
    }
}, 1);

system.runTimeout(() => {
    const entidades = EntityTypes.getAll().map((e) => e.id).sort();
    const blocos = BlockTypes.getAll().map((b) => b.id).sort();
    const itens = ItemTypes.getAll().map((i) => i.id).sort();

    console.warn("OPTISHIT_REGISTRO:" + JSON.stringify({ entidades, blocos, itens }));

    // Amostragem leve do ritmo do servidor usando Date.now() (resolucao de 1 ms)
    const inicioMs = Date.now();
    let ticks = 0;
    const id = system.runInterval(() => {
        ticks++;
        if (ticks >= 40) {
            system.clearRun(id);
            const duracaoMs = Date.now() - inicioMs;
            console.warn(
                "OPTISHIT_RITMO:" +
                    JSON.stringify({ ticks, media_ms: duracaoMs / ticks })
            );
        }
    }, 1);
}, 20);
