ui.theme.set(ui.theme.register {
	name = "ap-capture-charcoal",
	type = "dark",
	tokens = {
		background = "#101010",
		surface = {
			sunken = "#101010",
			base = "#191919",
			raised = "#242424",
			overlay = "#242424",
		},
		text = {
			primary = "#eeeeee",
			secondary = "#b3b3b3",
			tertiary = "#999999",
			disabled = "#777777",
		},
		border = "#353535",
		["border.subtle"] = "#2b2b2b",
		["border.strong"] = "#525252",
		accent = "#e4e4e4",
		["accent.hover"] = "#ffffff",
		["accent.text"] = "#181818",
		["focus.ring"] = "#bdbdbd",
		["button.bg"] = "#262626",
		["button.hover"] = "#333333",
		["button.pressed"] = "#3d3d3d",
		hover = "#ffffff12",
		pressed = "#ffffff20",
		selection = "#555555",
		["selection.item"] = "#393939",
		info = "#b3b3b3",
	},
})

local can_export = ui.shared("can_export", false)
local source_path = ui.shared("source_path", "")
local following = ui.shared("following", false)
local notice = ui.shared("notice", "")
local export_feedback = ui.shared("export_feedback", "")

local function compact_button(props)
	props.h = 28
	props.px = 10
	props.py = 0
	props.rounded = 5
	props.text_size = 13
	return ui.button(props)
end

local function export_disabled()
	return not can_export:get()
end

local function copy_json()
	local json = ui.call_sync("bag_json")
	if not json then
		export_feedback:set("Could not prepare JSON")
	elseif ui.clipboard.write(json) then
		export_feedback:set("Copied JSON to the clipboard")
	else
		export_feedback:set("Could not write to the clipboard")
	end
end

return ui.column {
	w_full = true,
	h_full = true,
	p = 20,
	gap = 16,
	bg = "$surface.sunken",
	ui.row {
		items = "center",
		gap = 8,
		ui.text { "Kibo bag", grow = 1, text_size = 24, weight = 650 },
		ui.show(
			following,
			function()
				return compact_button {
					"Stop listener",
					id = "stop-listener",
					on_click = ui.action("stop_live"),
				}
			end,
			function()
				return compact_button {
					"Start listener",
					id = "start-listener",
					variant = "primary",
					on_click = ui.action("start_listener"),
				}
			end
		),
	},
	ui.column {
		grow = 1,
		gap = 5,
		px = 14,
		py = 10,
		rounded = 8,
		bg = "$surface.base",
		border = 1,
		border_color = "$border.subtle",
		ui.text {
			id = "capture-source",
			text_size = 14,
			weight = 600,
			truncate = true,
			function()
				local source = source_path:get()
				return if source == "" then "No capture source" else source
			end,
		},
		ui.text { "{notice}", id = "capture-status", text_size = 13, color = "$text.secondary", wrap = true },
	},
	ui.row {
		items = "center",
		gap = 8,
		ui.text { "{export_feedback}", id = "export-feedback", grow = 1, min_w = 0, text_size = 12, color = "$text.secondary", wrap = true },
		compact_button { "Copy JSON", id = "copy-json", disabled = export_disabled, on_click = copy_json },
		compact_button {
			"Export JSON",
			id = "export-json",
			variant = "primary",
			disabled = export_disabled,
			on_click = ui.action("export_json"),
		},
	},
}
