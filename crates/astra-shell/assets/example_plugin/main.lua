-- AstraShell example plugin.
-- Reload from Settings > Plugins, or just save this file: the shell watches it.

astra.log("example plugin loaded")

-- Commands appear in the launcher under the ":" prefix.
astra.register_command("hello", "Say hello", function()
    astra.log("hello from Lua")
end)

-- Widgets can be placed on the bar (as "example.load") or on the desktop.
astra.register_widget("load", "System load", function()
    local s = astra.state()
    return string.format("CPU %.0f%% | RAM %.0f%% | ws %d", s.cpu, s.memory, s.workspace)
end)
