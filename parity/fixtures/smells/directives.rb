# Holds orders and totals them up.
# :reek:TooManyStatements { max_statements: 2 }
class Order
  # :reek:FeatureEnvy
  def total(cart)
    cart.items.map { |item| item.price * item.quantity }.sum + cart.shipping + cart.tax
  end

  # :reek:UtilityFunction { enabled: false }
  # :reek:UncommunicativeVariableName { accept: [x, /^y/] }
  def scale(x, y1, z)
    a = x * 2
    b = y1 * 3
    a + b + z
  end

  def apply(flag)
    if flag
      @state = 1
    else
      @state = 2
    end
    @state.nil? ? nil : @state
  end
end

module Helpers
  def self.long_parameter_list(a, b, c, d, e)
    [a, b, c, d, e]
  end
end
