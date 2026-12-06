class Shipping
  def initialize(width, height, depth)
    @width = width
    @height = height
    @depth = depth
  end

  def volume(width, height, depth) = width * height * depth
  def area(width, height, depth) = width * height + depth
  def surface(width, height, depth) = (width * height + height * depth) * 2

  def each_box(boxes)
    boxes.each do |box|
      box.items.each do |item|
        item.parts.each { |part| yield part }
      end
    end
  end

  private

  def unused_helper; end

  attr_writer :width
end
