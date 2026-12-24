-- EngineNG in-game side. Watches for a request from the desktop app, fits the
-- requested drivetrain to the player's vehicle, and respawns it.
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
  local car = req.cars and req.cars[model]
  if not car then return false, "'" .. tostring(model) .. "' was not part of the last build." end

  local data = extensions.core_vehicle_manager.getVehicleData(veh:getID())
  if not data or not data.config or not data.config.partsTree then
    return false, "Could not read this vehicle's configuration."
  end

  local config = deepcopy(data.config)
  -- Find every slot before changing any, so a miss leaves the car alone.
  local nodes = {}
  for i, pick in ipairs(car.slots) do
    nodes[i] = findSlot(config.partsTree, pick.slot)
    -- The first slot holds the engine. The rest only exist in some setups.
    if i == 1 and not nodes[i] then
      return false, "This vehicle has no '" .. tostring(pick.slot) .. "' slot."
    end
  end

  refreshParts(car.files)
  for i, pick in ipairs(car.slots) do
    if nodes[i] then
      nodes[i].chosenPartName = pick.part
      nodes[i].children = nil -- let the game fill in the new part's defaults
    end
  end
  veh:respawn(serialize(config))
  return true, "Fitted " .. tostring(req.title)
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
