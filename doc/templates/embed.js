/* The video facades of azul.rs.
 *
 * A YouTube video of a page is a dark box with a title and a play button (docgen/embed.rs). The page asks YouTube for
 * nothing. This file makes the frame when the visitor clicks the button: it reads the id of the video from the
 * data- attributes of the box and puts an <iframe> of youtube-nocookie.com in the box. Without this file the box holds
 * a plain link to the video (<noscript>), and the button is hidden by the rules in embed.css. */
(function () {
  'use strict';

  var ORIGIN = 'https://www.youtube-nocookie.com/embed/';

  // The address of the frame: the id (a playlist has none), the start time and the list, and a start at once, as the
  // click asked for it.
  function frameUrl(box) {
    var id = box.getAttribute('data-id');
    var start = box.getAttribute('data-start');
    var list = box.getAttribute('data-list');
    var query = [];
    if (start) query.push('start=' + encodeURIComponent(start));
    if (list) query.push('list=' + encodeURIComponent(list));
    query.push('autoplay=1');
    return ORIGIN + (id ? encodeURIComponent(id) : 'videoseries') + '?' + query.join('&');
  }

  function open(box) {
    var frame = box.querySelector('.fl-embed-frame');
    if (!frame || frame.querySelector('iframe')) return;
    var iframe = document.createElement('iframe');
    iframe.src = frameUrl(box);
    iframe.title = box.getAttribute('data-title') || 'YouTube video';
    iframe.setAttribute('loading', 'lazy');
    iframe.setAttribute('allow', box.getAttribute('data-allow') || '');
    iframe.setAttribute('sandbox', box.getAttribute('data-sandbox') || '');
    iframe.setAttribute('referrerpolicy', 'strict-origin-when-cross-origin');
    iframe.setAttribute('allowfullscreen', '');
    box.setAttribute('data-open', '');
    frame.textContent = '';
    frame.appendChild(iframe);
    iframe.focus();
  }

  document.addEventListener('click', function (event) {
    var target = event.target;
    var button = target && target.closest ? target.closest('.fl-embed-play') : null;
    var box = button ? button.closest('.fl-embed-facade') : null;
    if (box && box.getAttribute('data-provider') === 'youtube') open(box);
  });
})();
