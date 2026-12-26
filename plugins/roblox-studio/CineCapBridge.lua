--!strict
-- CineCap Bridge for Roblox Studio
-- Lightweight local plugin connecting Studio's camera to `cinecap serve` over localhost HTTP.
-- Repository: https://github.com/YT-the-DEV/cinecap
-- License: MIT

local HttpService = game:GetService("HttpService")
local RunService = game:GetService("RunService")
local Lighting = game:GetService("Lighting")
local Selection = game:GetService("Selection")
local StarterGui = game:GetService("StarterGui")

local DEFAULT_BASE_URL = "http://127.0.0.1:47821"
local POLL_INTERVAL = 0.25
local OFFLINE_BACKOFF = 2.0
local DOF_NAME = "CineCapDepthOfField"

local toolbar = plugin:CreateToolbar("CineCap")
local toggleButton = toolbar:CreateButton(
	"CineCap Bridge",
	"Connect or disconnect Roblox Studio camera bridge to cinecap serve",
	""
)
toggleButton.ClickableWhenViewportHidden = true

local connected = false
local running = false
local clientId: string? = nil
local activeConn: RBXScriptConnection? = nil
local activeCommandId: string? = nil
local savedCameraType: Enum.CameraType? = nil
local savedGuiState: { [string]: boolean } = {}
local baseUrl = DEFAULT_BASE_URL

local function easeInOutCubic(t: number): number
	if t < 0.5 then
		return 4 * t * t * t
	end
	local f = -2 * t + 2
	return 1 - (f * f * f) / 2
end

local function easeLinear(t: number): number
	return t
end

local function getEasing(name: string?): (number) -> number
	if name == "linear" then
		return easeLinear
	end
	return easeInOutCubic
end

local function toVec3(tbl: any, fallback: Vector3): Vector3
	if typeof(tbl) ~= "table" then
		return fallback
	end
	local x = tonumber(tbl.x) or fallback.X
	local y = tonumber(tbl.y) or fallback.Y
	local z = tonumber(tbl.z) or fallback.Z
	return Vector3.new(x, y, z)
end

local function vecToTable(v: Vector3)
	return { x = v.X, y = v.Y, z = v.Z }
end

local function getSelectionCenter(): Vector3?
	local items = Selection:Get()
	if #items == 0 then
		return nil
	end
	local first = items[1]
	if first:IsA("BasePart") then
		return first.Position
	elseif first:IsA("Model") then
		local cf, _size = first:GetBoundingBox()
		return cf.Position
	end
	return nil
end

local function requestJson(method: string, path: string, body: any?): (boolean, any)
	local headers: { [string]: string } = {
		["Content-Type"] = "application/json",
	}
	local req: any = {
		Url = baseUrl .. path,
		Method = method,
		Headers = headers,
	}
	if body ~= nil then
		local okEnc, encoded = pcall(function()
			return HttpService:JSONEncode(body)
		end)
		if not okEnc then
			return false, encoded
		end
		req.Body = encoded
	end
	local ok, resp = pcall(function()
		return HttpService:RequestAsync(req)
	end)
	if not ok or not resp or not resp.Success then
		return false, resp
	end
	local okDec, decoded = pcall(function()
		return HttpService:JSONDecode(resp.Body)
	end)
	if not okDec then
		return true, {}
	end
	return true, decoded
end

local function sendEvent(eventName: string, commandId: string?, data: any?)
	if not clientId then
		return
	end
	task.spawn(function()
		requestJson("POST", "/api/v1/bridge/event", {
			client_id = clientId,
			event = eventName,
			command_id = commandId,
			data = data or {},
		})
	end)
end

local function stopActiveShot(emitEvent: boolean)
	if activeConn then
		activeConn:Disconnect()
		activeConn = nil
	end
	local cam = workspace.CurrentCamera
	if cam and savedCameraType then
		cam.CameraType = savedCameraType
		savedCameraType = nil
	end
	if emitEvent and activeCommandId then
		sendEvent("shot_completed", activeCommandId, { cancelled = true })
	end
	activeCommandId = nil
end

local function ensureScriptableCamera(): Camera?
	local cam = workspace.CurrentCamera
	if not cam then
		return nil
	end
	if not savedCameraType then
		savedCameraType = cam.CameraType
	end
	cam.CameraType = Enum.CameraType.Scriptable
	return cam
end

local function reportCameraState(commandId: string?)
	local cam = workspace.CurrentCamera
	if not cam then
		sendEvent("shot_failed", commandId, { error = "No CurrentCamera available" })
		return
	end
	local sel = getSelectionCenter()
	sendEvent("camera_state", commandId, {
		position = vecToTable(cam.CFrame.Position),
		look_vector = vecToTable(cam.CFrame.LookVector),
		fov = cam.FieldOfView,
		selection_center = if sel then vecToTable(sel) else nil,
	})
	if commandId then
		sendEvent("command_ack", commandId, { ok = true })
	end
end

local function runOrbit(commandId: string, params: any)
	stopActiveShot(false)
	local cam = ensureScriptableCamera()
	if not cam then
		sendEvent("shot_failed", commandId, { error = "No CurrentCamera" })
		return
	end
	local fallbackCenter = getSelectionCenter() or (cam.CFrame.Position + cam.CFrame.LookVector * 20)
	local center = toVec3(params.center, fallbackCenter)
	local radius = tonumber(params.radius) or 25
	local height = tonumber(params.height) or 8
	local startAngle = math.rad(tonumber(params.start_angle_deg) or 0)
	local endAngle = math.rad(tonumber(params.end_angle_deg) or 360)
	local duration = math.max(0.25, tonumber(params.duration) or 6)
	local fov = tonumber(params.fov)
	local ease = getEasing(params.easing)
	if fov then
		cam.FieldOfView = math.clamp(fov, 20, 110)
	end

	activeCommandId = commandId
	sendEvent("shot_started", commandId, { action = "orbit", duration = duration })

	local startClock = os.clock()
	activeConn = RunService.RenderStepped:Connect(function()
		local elapsed = os.clock() - startClock
		local alpha = math.clamp(elapsed / duration, 0, 1)
		local t = ease(alpha)
		local angle = startAngle + (endAngle - startAngle) * t
		local pos = Vector3.new(
			center.X + math.cos(angle) * radius,
			center.Y + height,
			center.Z + math.sin(angle) * radius
		)
		cam.CFrame = CFrame.lookAt(pos, center)
		if alpha >= 1 then
			local doneId = activeCommandId
			stopActiveShot(false)
			sendEvent("shot_completed", doneId, { action = "orbit", ok = true })
		end
	end)
end

local function runDolly(commandId: string, params: any)
	stopActiveShot(false)
	local cam = ensureScriptableCamera()
	if not cam then
		sendEvent("shot_failed", commandId, { error = "No CurrentCamera" })
		return
	end
	local startPos = toVec3(params.from, cam.CFrame.Position)
	local endPos = toVec3(params.to, startPos + cam.CFrame.LookVector * 20)
	local lookTarget = params.look_at and toVec3(params.look_at, endPos) or nil
	local startFov = tonumber(params.start_fov) or cam.FieldOfView
	local endFov = tonumber(params.end_fov) or startFov
	local duration = math.max(0.25, tonumber(params.duration) or 4)
	local ease = getEasing(params.easing)

	activeCommandId = commandId
	sendEvent("shot_started", commandId, { action = "dolly", duration = duration })

	local startClock = os.clock()
	activeConn = RunService.RenderStepped:Connect(function()
		local elapsed = os.clock() - startClock
		local alpha = math.clamp(elapsed / duration, 0, 1)
		local t = ease(alpha)
		local pos = startPos:Lerp(endPos, t)
		if lookTarget then
			cam.CFrame = CFrame.lookAt(pos, lookTarget)
		else
			cam.CFrame = CFrame.lookAt(pos, pos + cam.CFrame.LookVector)
		end
		cam.FieldOfView = math.clamp(startFov + (endFov - startFov) * t, 20, 110)
		if alpha >= 1 then
			local doneId = activeCommandId
			stopActiveShot(false)
			sendEvent("shot_completed", doneId, { action = "dolly", ok = true })
		end
	end)
end

local function runKeyframes(commandId: string, params: any)
	stopActiveShot(false)
	local cam = ensureScriptableCamera()
	local kfs = params.keyframes
	if not cam or typeof(kfs) ~= "table" or #kfs < 2 then
		sendEvent("shot_failed", commandId, { error = "Provide at least 2 keyframes." })
		return
	end
	local ease = getEasing(params.easing)
	activeCommandId = commandId
	sendEvent("shot_started", commandId, { action = "keyframes", count = #kfs })

	local segIndex = 1
	local segStartClock = os.clock()
	activeConn = RunService.RenderStepped:Connect(function()
		local a = kfs[segIndex]
		local b = kfs[segIndex + 1]
		if not a or not b then
			local doneId = activeCommandId
			stopActiveShot(false)
			sendEvent("shot_completed", doneId, { action = "keyframes", ok = true })
			return
		end
		local segDur = math.max(0.1, tonumber(b.duration) or 2)
		local alpha = math.clamp((os.clock() - segStartClock) / segDur, 0, 1)
		local t = ease(alpha)

		local posA = toVec3(a.position, cam.CFrame.Position)
		local posB = toVec3(b.position, posA)
		local lookA = toVec3(a.look_at, posA + cam.CFrame.LookVector * 10)
		local lookB = toVec3(b.look_at, lookA)
		local fovA = tonumber(a.fov) or cam.FieldOfView
		local fovB = tonumber(b.fov) or fovA

		cam.CFrame = CFrame.lookAt(posA:Lerp(posB, t), lookA:Lerp(lookB, t))
		cam.FieldOfView = math.clamp(fovA + (fovB - fovA) * t, 20, 110)

		if alpha >= 1 then
			segIndex += 1
			segStartClock = os.clock()
		end
	end)
end

local function handleCommand(cmd: any)
	local action = tostring(cmd.action or "")
	local commandId = cmd.command_id and tostring(cmd.command_id) or nil
	local params = typeof(cmd.params) == "table" and cmd.params or {}

	if action == "orbit" then
		runOrbit(commandId or "", params)
	elseif action == "dolly" then
		runDolly(commandId or "", params)
	elseif action == "keyframes" then
		runKeyframes(commandId or "", params)
	elseif action == "set_camera" then
		stopActiveShot(false)
		local cam = ensureScriptableCamera()
		if cam then
			local pos = toVec3(params.position, cam.CFrame.Position)
			local look = toVec3(params.look_at, pos + cam.CFrame.LookVector * 10)
			cam.CFrame = CFrame.lookAt(pos, look)
			if params.fov then
				cam.FieldOfView = math.clamp(tonumber(params.fov) or cam.FieldOfView, 20, 110)
			end
		end
		reportCameraState(commandId)
	elseif action == "set_fov" then
		local cam = workspace.CurrentCamera
		if cam and params.fov then
			cam.FieldOfView = math.clamp(tonumber(params.fov) or 70, 20, 110)
		end
		reportCameraState(commandId)
	elseif action == "set_dof" then
		local existing = Lighting:FindFirstChild(DOF_NAME)
		if params.enabled == false then
			if existing then
				existing:Destroy()
			end
		else
			local dof: DepthOfFieldEffect
			if existing and existing:IsA("DepthOfFieldEffect") then
				dof = existing
			else
				dof = Instance.new("DepthOfFieldEffect")
				dof.Name = DOF_NAME
				dof.Parent = Lighting
			end
			dof.FocusDistance = tonumber(params.focus_distance) or 25
			dof.InFocusRadius = tonumber(params.in_focus_radius) or 15
			dof.NearIntensity = math.clamp(tonumber(params.near_intensity) or 0.15, 0, 1)
			dof.FarIntensity = math.clamp(tonumber(params.far_intensity) or 0.35, 0, 1)
		end
		sendEvent("command_ack", commandId, { ok = true, action = "set_dof" })
	elseif action == "hide_ui" then
		pcall(function()
			savedGuiState["ShowDevelopmentGui"] = StarterGui.ShowDevelopmentGui
			StarterGui.ShowDevelopmentGui = false
		end)
		sendEvent("command_ack", commandId, { ok = true, action = "hide_ui" })
	elseif action == "restore_ui" then
		pcall(function()
			if savedGuiState["ShowDevelopmentGui"] ~= nil then
				StarterGui.ShowDevelopmentGui = savedGuiState["ShowDevelopmentGui"]
			else
				StarterGui.ShowDevelopmentGui = true
			end
		end)
		sendEvent("command_ack", commandId, { ok = true, action = "restore_ui" })
	elseif action == "get_camera" then
		reportCameraState(commandId)
	elseif action == "stop" then
		stopActiveShot(true)
	else
		sendEvent("shot_failed", commandId, { error = "Unknown action: " .. action })
	end
end

local function registerClient(): boolean
	local ok, resp = requestJson("POST", "/api/v1/bridge/register", {
		client_id = clientId,
		app = "roblox-studio",
		name = game.Name ~= "" and game.Name or "Roblox Studio",
		version = "0.1.0",
		capabilities = {
			"orbit",
			"dolly",
			"keyframes",
			"set_camera",
			"set_fov",
			"set_dof",
			"hide_ui",
			"restore_ui",
			"get_camera",
			"stop",
		},
	})
	if ok and typeof(resp) == "table" and resp.client_id then
		clientId = tostring(resp.client_id)
		connected = true
		print("[CineCap] Connected to " .. baseUrl .. " (client_id=" .. tostring(clientId) .. ")")
		reportCameraState(nil)
		return true
	end
	connected = false
	return false
end

local function startBridge()
	if running then
		return
	end
	running = true
	toggleButton:SetActive(true)
	task.spawn(function()
		while running do
			if not connected then
				if not registerClient() then
					task.wait(OFFLINE_BACKOFF)
					continue
				end
			end
			local ok, resp = requestJson("GET", "/api/v1/bridge/poll?client_id=" .. HttpService:UrlEncode(tostring(clientId)), nil)
			if not ok then
				connected = false
				task.wait(OFFLINE_BACKOFF)
				continue
			end
			if typeof(resp) == "table" and typeof(resp.commands) == "table" then
				for _, cmd in ipairs(resp.commands) do
					local okCmd, errCmd = pcall(handleCommand, cmd)
					if not okCmd then
						warn("[CineCap] Command error: " .. tostring(errCmd))
					end
				end
			end
			task.wait(POLL_INTERVAL)
		end
	end)
end

local function stopBridge()
	running = false
	connected = false
	stopActiveShot(false)
	toggleButton:SetActive(false)
	print("[CineCap] Disconnected")
end

toggleButton.Click:Connect(function()
	if running then
		stopBridge()
	else
		startBridge()
	end
end)

plugin.Unloading:Connect(function()
	stopBridge()
end)
