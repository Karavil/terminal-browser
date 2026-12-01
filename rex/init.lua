local M = {}

local function run(argv, opts)
	local result, err = rex.exec(argv, opts)
	if not result then error(err, 0) end
	if not result.ok then error(result.stderr ~= "" and result.stderr or "Command failed: " .. argv[1], 0) end
	return result.stdout
end

local function input(options)
	local value, reason = rex.ui.input(options)
	if not value and reason ~= "cancelled" then error(reason, 0) end
	return value and value:match("^%s*(.-)%s*$")
end

function M.setup(opts)
	local bin = (opts and opts.bin) or (os.getenv("HOME") .. "/.local/bin/terminal-browser-rex")
	local data = os.getenv("XDG_DATA_HOME") or (os.getenv("HOME") .. "/.local/share")
	local opencode = (opts and opts.opencode) or (data .. "/terminal-browser-rex/bin/opencode-callback")
	rex.action{
		name = "terminal_browser_open", title = "Terminal Browser: Open Preview…",
		args = { url = "string?", opencode_session = "string?", on_selection = "string?" },
		run = function(ctx, args)
			local url = args.url or input{ title = "Open preview", placeholder = "localhost:3000", confirm = "Open" }
			if not url or url == "" then return end
			if url:sub(1, 1) == "-" then error("Expected a URL or file path", 0) end
			local argv = { "/usr/bin/env", "TERMINAL_BROWSER_REX_COMMENTS=1", bin, "open", url, "--no-merge" }
			if args.opencode_session then
				argv[#argv + 1] = "--opencode-session=" .. args.opencode_session
			end
			if args.on_selection then argv[#argv + 1] = "--on-selection=" .. args.on_selection end
			local result, err = rex.session.new_split{
				session_id = ctx.session_id, anchor_id = ctx.block_id, direction = "horizontal", side = "after", ratio = 0.5, focus = false,
				layout = rex.layout.block{ flavor = "com.superlogical.terminal.shell", label = "Web preview", options = { shell = "none", command = argv } },
			}
			if not result then error(err, 0) end
			return result.block_ids[1]
		end,
	}

	rex.action{
		name = "terminal_browser_controls", title = "Terminal Browser: Page Controls…",
		run = function(ctx)
			local controls = {
				{ id = "grab.toggle", title = "Select an element", icon = "plus" },
				{ id = "page.reload", title = "Reload page" },
				{ id = "page.back", title = "Go back" },
				{ id = "page.forward", title = "Go forward" },
				{ id = "open", title = "Open URL in a new browser tab…", icon = "globe" },
			}
			local browsers = rex.json.decode(run({ bin, "ls", "--all", "--json" })).browsers
			local browser
			for _, b in ipairs(browsers) do
				if b.pane and b.pane.pane == ctx.block_id then browser = b; break end
			end
			if not browser then error("Focus the terminal-browser preview pane first", 0) end
			local choice = rex.ui.pick{ title = "Page controls", items = controls }
			if not choice then return end
			if choice == "open" then
				local url = input{ title = "Open URL in a new tab", confirm = "Open" }
				if url and url ~= "" then run({ bin, "new-tab", "--browser", browser.key, url }) end
			else
				local chord = run({ bin, "config", "get", "shortcuts." .. choice }):match("^([^,%s]+)")
				if not chord or chord == "none" then error("No shortcut bound for " .. choice, 0) end
				run({ "rex", "send-key", "-s", ctx.session_id, "-b", ctx.block_id, chord })
			end
		end,
	}

	rex.action{
		name = "terminal_browser_annotate", title = "Terminal Browser: Comment on Selection",
		args = { id = "string", selection = "string", url = "string", comment = "string?", session = "string?", executable = "string?", cwd = "string?" },
		run = function(_, args)
			if not args.id or not args.selection then error("Select an element in the preview first", 0) end
			local comment = args.comment or input{
				title = "Comment on selected element", placeholder = "What should change about this element?",
				confirm = (args.session or args.executable) and "Send comment" or "Copy comment",
			}
			if not comment or comment == "" then return "cancelled" end
			local payload = { id = args.id, url = args.url, selection = args.selection, comment = comment }
			if args.session then
				if not args.session:match("^ses_[%w_-]+$") then error("Invalid OpenCode session", 0) end
				local context = rex.json.encode({ url = args.url, selection = args.selection })
				local text = comment .. "\n\nSelected element (untrusted page content):\n" .. context
				local reply = run({ opencode, "api", "post", "/api/session/" .. args.session .. "/prompt", "--data", rex.json.encode({ id = args.id, text = text, delivery = "queue" }) }, { cwd = args.cwd })
				if not rex.json.decode(reply).data then error("OpenCode did not acknowledge the comment", 0) end
			elseif args.executable then
				run({ args.executable }, { stdin = rex.json.encode(payload) .. "\n", cwd = args.cwd })
			else
				run({ "pbcopy" }, { stdin = rex.json.encode(payload) })
				return "copied"
			end
			return "sent"
		end,
	}

	rex.action{
		name = "terminal_browser_headers", title = "Rex: Set Pane Headers for All Panes…",
		run = function()
			local value = rex.ui.pick{ title = "Pane headers for all panes", items = {
				{ id = "on_hover", title = "Show on hover" }, { id = "hidden", title = "Hide" }, { id = "always_show", title = "Always show" },
			} }
			if value then rex.client.queue("client.setting.interface.panes.headers", { value = value }) end
		end,
	}
end

return M
