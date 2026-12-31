import { BlockTypes, EntityTypes, ItemStack, ItemTypes, system, world } from "@minecraft/server";
import { collectRuntimeStats } from "@minecraft/debug-utilities";
import * as gt from "@minecraft/server-gametest";

let entidadesCustom = [];
let blocosCustom = [];
let itensCustom = [];

function ehCustom(id) {
    return !id.startsWith("minecraft:") && !id.startsWith("optishit:");
}

function emitirRuntimeStats() {
    try {
        const stats = collectRuntimeStats();
        console.warn("OPTISHIT_RUNTIME:" + JSON.stringify(stats));
    } catch (_e) {
        // Ignora se collectRuntimeStats nao estiver disponivel
    }
}

gt.register("optishit", "cenario_addon", (test) => {
    const dim = world.getDimension("overworld");
    let jogadorSimulado = false;
    let entidadesTestadas = 0;
    let blocosTestados = 0;
    let itensTestados = 0;
    let errosCapturados = 0;

    let sim = null;
    try {
        sim = test.spawnSimulatedPlayer({ x: 1, y: 1, z: 1 }, "OptishitSim");
        jogadorSimulado = Boolean(sim);
    } catch (_e) {
        errosCapturados++;
    }

    // Amostra controlada (max 4 por tipo) para exercitar entidades, blocos e itens customizados
    for (let i = 0; i < Math.min(4, entidadesCustom.length); i++) {
        try {
            test.spawn(entidadesCustom[i], { x: 2, y: 1, z: i % 3 });
            entidadesTestadas++;
        } catch (_e) {
            errosCapturados++;
        }
    }

    for (let i = 0; i < Math.min(4, blocosCustom.length); i++) {
        try {
            test.setBlockType(blocosCustom[i], { x: 0, y: 0, z: i % 3 });
            blocosTestados++;
        } catch (_e) {
            errosCapturados++;
        }
    }

    if (sim) {
        for (let i = 0; i < Math.min(4, itensCustom.length); i++) {
            try {
                const stack = new ItemStack(itensCustom[i], 1);
                sim.useItem(stack);
                itensTestados++;
            } catch (_e) {
                errosCapturados++;
            }
        }
    }

    console.warn(
        "OPTISHIT_CENARIO:" +
            JSON.stringify({
                jogador_simulado: jogadorSimulado,
                entidades_testadas: entidadesTestadas,
                blocos_testados: blocosTestados,
                itens_testados: itensTestados,
                erros_capturados: errosCapturados,
            })
    );

    const inicioMs = Date.now();
    const janelaTicks = 60;
    test.runAfterDelay(janelaTicks, () => {
        const duracaoMs = Date.now() - inicioMs;
        console.warn(
            "OPTISHIT_RITMO:" +
                JSON.stringify({ ticks: janelaTicks, media_ms: duracaoMs / janelaTicks })
        );
        emitirRuntimeStats();
        const _ = dim;
        test.succeed();
    });
})
    .maxTicks(1600)
    .structureName("optishit:empty");

system.runTimeout(() => {
    try {
        world.getDimension("overworld").runCommand("gamerule doMobSpawning false");
    } catch (_e) {}
}, 1);

system.runTimeout(() => {
    const entidades = EntityTypes.getAll().map((e) => e.id).sort();
    const blocos = BlockTypes.getAll().map((b) => b.id).sort();
    const itens = ItemTypes.getAll().map((i) => i.id).sort();

    entidadesCustom = entidades.filter(ehCustom);
    blocosCustom = blocos.filter(ehCustom);
    itensCustom = itens.filter(ehCustom);

    console.warn("OPTISHIT_REGISTRO:" + JSON.stringify({ entidades, blocos, itens }));
    emitirRuntimeStats();
}, 20);

system.runTimeout(() => {
    try {
        world.getDimension("overworld").runCommand("gametest run optishit:cenario_addon");
    } catch (_e) {}
}, 25);
