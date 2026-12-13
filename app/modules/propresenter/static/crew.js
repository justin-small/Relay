/* The crew page's Slides tab (#811): the slide view, read only while the tab is in front. */
(function () {
  'use strict';
  const box = document.getElementById('ppCrew');
  if (!box || !window.RelaySlideView) return;
  window.RelaySlideView.create(box, {
    base: '/api/admin/propresenter/live',
    active: function () { return !box.closest('[role=tabpanel]').hidden; },
  });
})();
