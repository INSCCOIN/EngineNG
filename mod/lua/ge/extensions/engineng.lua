-- EngineNG in-game side. Watches for a request from the desktop app, fits the
-- requested part to the player's vehicle, and respawns it.
local M = {}

local REQUEST = "/engineng/apply.json"
local STATUS = "/engineng/status.json"
local INTERVAL = 0.5

local timer = 0
local lastId = nil

local function report(id, ok, message)
  jsonWriteFile(STATUS, {id = id, ok = ok, message = message}, true)
  log(ok and "I" or "E", "engineng", message)
  guihooks.trigger("toastrMsg", {type = ok and "success" or "error", title = "EngineNG", msg = message})
end

-- Tell the part loader that files changed on disk, so it re-reads them.
local function refreshParts(files)
  local ok, io = pcall(require, "jbeam/io")
  if not ok or type(io) ~= "table" or type(io.onFileChanged) ~= "function" then return false end
  for _, file in ipairs(files or {}) do
    pcall(io.onFileChanged, file, "modified")
  end
  return true
end

-- Depth-first search for a slot in the parts tree.
local function findSlot(node, slot)
  for id, child in pairs(node.children or {}) do
    if id == slot or child.id == slot then return child end
    -- Newer slots can accept part types under a different slot name.
    for _, allowed in ipairs(child.allowTypes or {}) do
      if allowed == slot then return child end
    end
    local found = findSlot(child, slot)
    if found then return found end
  end
end

local function apply(req)
  local veh = getPlayerVehicle(0)
  if not veh then return false, "Spawn a vehicle first." end

  local model = veh:getJBeamFilename()
  if req.namespace ~= "common" and model ~= req.namespace then
    return false, "This part is for '" .. tostring(req.namespace) .. "', but you are in '" .. tostring(model) .. "'."
  end

  local data = extensions.core_vehicle_manager.getVehicleData(veh:getID())
  if not data or not data.config then return false, "Could not read this vehicle's configuration." end

  local config = deepcopy(data.config)
  local node = config.partsTree and findSlot(config.partsTree, req.slot)
  if not node then return false, "This vehicle has no '" .. tostring(req.slot) .. "' slot." end

  refreshParts(req.files)
  node.chosenPartName = req.part
  node.children = nil -- let the game fill in the new part's own defaults
  veh:respawn(serialize(config))
  return true, "Fitted " .. req.part
end

local function onUpdate(dtReal)
  timer = timer + dtReal
  if timer < INTERVAL then return end
  timer = 0
  if not FS:fileExists(REQUEST) then return end
  local req = jsonReadFile(REQUEST)
  if type(req) ~= "table" or not req.id or req.id == lastId then return end
  lastId = req.id
  FS:removeFile(REQUEST)
  local ran, ok, message = pcall(apply, req)
  if not ran then ok, message = false, "Script error: " .. tostring(ok) end
  report(req.id, ok, message)
end

M.onUpdate = onUpdate
return M
