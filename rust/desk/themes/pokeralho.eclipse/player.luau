--!strict
-- Music player of the Eclipse theme: cover, title, line being sung and the spectrum. It only runs when one of the
-- things it listens to changes; the runtime draws the spectrum by itself, so nothing here runs 60 times a second.
local desk = require("@darkhub/desk")
local ui, media, lyrics = desk.ui, desk.media, desk.lyrics

return desk.widget(function(props)
    local song = media.now()
    if not song then
        return ui.empty { icon = "Music", text = desk.t("Nada tocando", "Nothing playing") }
    end

    -- a child that is false or nil is left out
    local sung = props.lyrics and lyrics.at(song)
    return ui.column {
        gap = 10,
        ui.row {
            gap = 12, align = "center",
            ui.image { src = song.cover, size = 52, radius = "control" },
            ui.column {
                grow = 1,
                ui.text { song.title, style = "strong", lines = 1 },
                ui.text { song.artist, style = "muted", lines = 1 },
            },
            ui.icon_button { icon = "ChevronLeft", label = desk.t("Anterior", "Previous"), on_click = media.previous },
            ui.icon_button {
                icon = if song.playing then "Pause" else "Play",
                label = if song.playing then desk.t("Pausar", "Pause") else desk.t("Tocar", "Play"),
                on_click = media.toggle,
            },
            ui.icon_button { icon = "ChevronRight", label = desk.t("Próxima", "Next"), on_click = media.next },
        },
        props.visualizer and ui.spectrum { bars = props.bars, height = 34, color = "corona" },
        sung and ui.lyrics { lines = sung.lines, at = sung.index, around = 1, style = "display" },
        ui.progress { value = song.position, max = song.length, on_seek = media.seek },
    }
end)
