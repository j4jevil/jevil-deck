// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// The widget registry: W[type] = { needs: [data kinds], bare?, create(box, ctx) -> { update(kind), destroy() } }.
// On its own so the widget modules can fill it while main.js is still loading.
export const W = {};
