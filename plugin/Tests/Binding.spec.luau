--!strict
local litmus = require("../../submodules/litmus/lib")
local binding = require("../Binding")

local expect = litmus.expect
local test = litmus.test

test("abandoning takes every negative id and leaves the others", function(): ()
    binding.clear()
    local settled: any, first: any, second: any = {}, {}, {}
    binding.bind(7, settled)
    expect.truthy(binding.bindNext(first) == -1 and binding.bindNext(second) == -2)
    expect.truthy(binding.id(second) == -2 and binding.instance(-2) == second)
    expect.truthy(binding.count() == 3)

    binding.abandon()
    expect.truthy(binding.id(first) == nil and binding.id(second) == nil)
    expect.truthy(binding.instance(-1) == nil and binding.instance(-2) == nil)
    expect.truthy(binding.id(settled) == 7 and binding.instance(7) == settled)
    expect.truthy(binding.count() == 1)
end)

test("an abandoned id is given again, to whichever instance is next", function(): ()
    binding.clear()
    local first: any, second: any, third: any = {}, {}, {}
    binding.bindNext(first)
    binding.bindNext(second)
    binding.abandon()

    expect.truthy(binding.bindNext(second) == -1)
    expect.truthy(binding.id(second) == -1 and binding.id(first) == nil)
    expect.truthy(binding.instance(-2) == nil)
    expect.truthy(binding.bindNext(third) == -2)
    expect.truthy(binding.id(third) == -2 and binding.instance(-2) == third and binding.id(first) == nil)
    expect.truthy(binding.count() == 2)

    expect.truthy(binding.sweep(1) == false)
    expect.truthy(binding.id(second) == -1 and binding.instance(-1) == second)
    expect.truthy(binding.id(third) == -2 and binding.instance(-2) == third)
    expect.truthy(binding.id(first) == nil and binding.count() == 2)

    binding.rebind(second, 40, 7)
    expect.truthy(binding.id(second) == 40 and binding.instance(-1) == nil and binding.parentId(second) == 7)
    expect.truthy(binding.unbind(third) == -2 and binding.count() == 1)
    binding.abandon()
    expect.truthy(binding.id(second) == 40 and binding.count() == 1)
end)

test("an instance not walked again loses its abandoned id, before and after the sweep", function(): ()
    binding.clear()
    local first: any, second: any, other: any = {}, {}, {}
    binding.bindNext(first)
    binding.bindNext(second)
    binding.abandon()
    binding.bindNext(other)
    expect.truthy(binding.id(first) == nil and binding.id(second) == nil and binding.id(other) == -1)
    expect.truthy(binding.sweep(1) == false)
    expect.truthy(binding.id(first) == nil and binding.id(second) == nil)
    expect.truthy(binding.id(other) == -1 and binding.instance(-1) == other and binding.instance(-2) == nil)
    expect.truthy(binding.count() == 1)
end)

test("unbinding or binding an instance whose id was abandoned counts nothing twice", function(): ()
    binding.clear()
    local first: any, second: any = {}, {}
    binding.bindNext(first)
    binding.bindNext(second)
    binding.abandon()
    expect.truthy(binding.unbind(first) == nil and binding.count() == 0)
    binding.bind(9, second)
    expect.truthy(binding.id(second) == 9 and binding.count() == 1)
    binding.sweep(1)
    expect.truthy(binding.id(second) == 9 and binding.instance(9) == second)
end)

test("an id tether gave and a negative id of the same size are different instances", function(): ()
    binding.clear()
    local real: any, first: any, second: any = {}, {}, {}
    binding.bind(2, real)
    binding.bindNext(first)
    binding.bindNext(second)
    expect.truthy(binding.instance(2) == real and binding.instance(-2) == second)
    expect.truthy(binding.id(real) == 2 and binding.id(second) == -2)

    binding.rebind(second, 1, 2)
    expect.truthy(binding.instance(1) == second and binding.instance(-1) == first and binding.instance(-2) == nil)
    binding.abandon()
    expect.truthy(binding.instance(1) == second and binding.instance(2) == real and binding.id(first) == nil)
    expect.truthy(binding.count() == 2)
    expect.truthy(not pcall(binding.bind, -1, first))
end)
