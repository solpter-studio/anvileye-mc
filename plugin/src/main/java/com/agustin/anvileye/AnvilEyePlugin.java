package com.agustin.anvileye;

import org.bukkit.command.PluginCommand;
import org.bukkit.plugin.java.JavaPlugin;

public final class AnvilEyePlugin extends JavaPlugin {

    private ScanManager scanManager;

    @Override
    public void onEnable() {
        saveDefaultConfig();

        try {
            NativeBridge.load(getDataFolder().toPath().resolve("native"));
        } catch (Throwable t) {
            getLogger().severe("No se pudo cargar el núcleo Rust: " + t);
            getServer().getPluginManager().disablePlugin(this);
            return;
        }

        getLogger().info("Librería nativa: " + NativeBridge.loadedPath());
        getLogger().info("Núcleo AnvilEye versión " + NativeBridge.version());

        this.scanManager = new ScanManager(this);

        PluginCommand command = getCommand("rscan");
        if (command != null) {
            ScanCommand executor = new ScanCommand(this);
            command.setExecutor(executor);
            command.setTabCompleter(executor);
        } else {
            getLogger().severe("No se encontró el comando rscan en plugin.yml");
        }

        getLogger().info("AnvilEye habilitado.");
    }

    @Override
    public void onDisable() {
        if (scanManager != null) {
            scanManager.shutdown();
        }
        getLogger().info("AnvilEye deshabilitado.");
    }

    public ScanManager scans() {
        return scanManager;
    }
}
