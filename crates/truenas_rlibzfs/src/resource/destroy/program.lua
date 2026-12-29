-- SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
-- SPDX-License-Identifier: MIT

local args = ...
local failed = {}
for i, name in ipairs(args["names"]) do
    if zfs.exists(name) and zfs.get_prop(name, "guid") == args["guids"][i] then
        local err
        if string.find(name, "@", 1, true) then
            err = zfs.sync.destroy{name, defer = args["defer"]}
        else
            err = zfs.sync.destroy(name)
        end
        if err ~= 0 then
            failed[name] = err
        end
    end
end
return failed
